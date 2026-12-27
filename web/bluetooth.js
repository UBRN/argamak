// The way to a Bluetooth LE adapter through the browser (Web Bluetooth: Chrome on Android and on
// computers; Safari has none). Which device is an adapter, and which part of it carries the talk, is
// decided by the core. Nothing is written before that.

/** The bytes every Bluetooth LE device takes in one write. */
const PIECE = 20;

export const hasBluetooth = () => typeof navigator !== "undefined" && "bluetooth" in navigator;

const describe = async (service) => ({
  uuid: service.uuid,
  characteristics: (await service.getCharacteristics()).map(({ uuid, properties }) => ({
    uuid,
    notify: properties.notify || properties.indicate,
    write: properties.write,
    write_without_response: properties.writeWithoutResponse,
  })),
});

/** What arrived and nobody has read yet. */
class Heard {
  #pieces = [];
  #closed = false;
  #wake = () => {};

  add(bytes) {
    this.#pieces.push(...bytes);
    this.#wake();
  }

  close() {
    this.#closed = true;
    this.#wake();
  }

  /** What came before the link closed is still given. */
  async next(ms) {
    if (!this.#pieces.length && !this.#closed && ms > 0) {
      let timer;
      await new Promise((done) => {
        this.#wake = done;
        timer = setTimeout(done, ms);
      });
      clearTimeout(timer);
      this.#wake = () => {};
    }
    if (this.#pieces.length) return Uint8Array.from(this.#pieces.splice(0));
    if (this.#closed) throw new Error("the Bluetooth connection closed");
    return null;
  }
}

/**
 * Lets the person choose a device and connects to it. Has to be called from a click.
 *
 * @param {{ask: Function}} core
 * @param {Bluetooth} bluetooth
 */
export async function connect(core, bluetooth = navigator.bluetooth) {
  // Every device is shown: adapters go by many names, and the core refuses what is none.
  const device = await bluetooth.requestDevice({
    acceptAllDevices: true,
    optionalServices: await core.ask({ ask: "services" }),
  });
  let heard = new Heard();
  let channel;
  let put;
  let stopListening = () => {};
  let renewing = false;

  /** Connects, finds the part that carries the talk, and listens to it. */
  async function attach() {
    const server = await device.gatt.connect();
    // Known from the first time on. The core cannot be asked while it waits for a new connection.
    channel ??= await core.ask({
      ask: "channel",
      name: link.name,
      services: await Promise.all((await server.getPrimaryServices()).map(describe)),
    });
    const service = await server.getPrimaryService(channel.service);
    const [notifier, writer] = await Promise.all(
      [channel.notify, channel.write].map((uuid) => service.getCharacteristic(uuid)),
    );
    const mine = new Heard();
    const listen = ({ target: { value } }) => {
      mine.add(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    };
    notifier.addEventListener("characteristicvaluechanged", listen);
    stopListening = () => notifier.removeEventListener("characteristicvaluechanged", listen);
    await notifier.startNotifications();
    heard = mine;
    put = (piece) =>
      channel.confirmed ? writer.writeValueWithResponse(piece) : writer.writeValueWithoutResponse(piece);
  }

  function closed() {
    // The old connection may be reported as closed when the new one is there already.
    if (renewing || !link.open) return;
    link.open = false;
    heard.close();
    link.onclose();
  }

  const giveUp = (cause) => {
    renewing = false;
    device.gatt.disconnect();
    closed();
    throw cause;
  };

  const link = {
    name: device.name ?? "",
    open: true,
    onclose: () => {},
    async write(bytes) {
      for (let at = 0; at < bytes.length; at += PIECE) await put(bytes.slice(at, at + PIECE));
    },
    read: (ms) => heard.next(ms),
    async renew() {
      if (!link.open) throw new Error("the Bluetooth connection closed");
      renewing = true;
      stopListening();
      device.gatt.disconnect();
      await attach().catch(giveUp);
      renewing = false;
    },
    close: () => device.gatt.disconnect(),
  };
  device.addEventListener("gattserverdisconnected", closed);
  // A device whose name is no adapter's is not even connected to.
  await core
    .ask({ ask: "check", name: link.name })
    .then(attach)
    .catch(giveUp);
  return link;
}
