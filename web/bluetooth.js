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

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** Bluetooth can keep a page waiting for ever. */
async function limited(work, ms) {
  let timer;
  const late = new Promise((_, fail) => {
    timer = setTimeout(() => fail(new Error("Bluetooth did not answer in time")), ms);
  });
  try {
    return await Promise.race([work, late]);
  } finally {
    clearTimeout(timer);
  }
}

/** Longest waits, in milliseconds. While it connects, a person may have to accept a pairing. */
const LIMITS = { attach: 45_000, write: 3_000 };

/** Pauses before each try to connect again. Android lets go of a connection some time after it says so. */
const RENEW = [300, 700, 1500];

/**
 * Lets the person choose a device and connects to it. Has to be called from a click.
 *
 * @param {{ask: Function}} core
 * @param {Bluetooth} bluetooth
 * @param {{attach?: number, write?: number}} limits
 */
export async function connect(core, bluetooth = navigator.bluetooth, limits = {}) {
  const limit = { ...LIMITS, ...limits };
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
  /** Counts tries to connect, so that one that comes too late changes nothing. */
  let attempt = 0;

  /** Connects, finds the part that carries the talk, and listens to it. */
  async function attach() {
    const mine = ++attempt;
    const step = async (work) => {
      const done = await work;
      if (mine !== attempt) throw new Error("the Bluetooth connection closed");
      return done;
    };
    const server = await step(device.gatt.connect());
    if (!channel) {
      const services = await step(server.getPrimaryServices());
      const described = await step(Promise.all(services.map(describe)));
      channel = await step(core.ask({ ask: "channel", name: link.name, services: described }));
    }
    const service = await step(server.getPrimaryService(channel.service));
    const [notifier, writer] = await step(
      Promise.all([channel.notify, channel.write].map((uuid) => service.getCharacteristic(uuid))),
    );
    const fresh = new Heard();
    const listen = ({ target: { value } }) => {
      fresh.add(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    };
    notifier.addEventListener("characteristicvaluechanged", listen);
    const stop = () => notifier.removeEventListener("characteristicvaluechanged", listen);
    try {
      await step(notifier.startNotifications());
    } catch (cause) {
      stop();
      throw cause;
    }
    stopListening = stop;
    heard = fresh;
    put = (piece) =>
      channel.confirmed ? writer.writeValueWithResponse(piece) : writer.writeValueWithoutResponse(piece);
  }

  function closed() {
    // The old connection may be reported as closed while the new one is being made.
    if (renewing || !link.open) return;
    link.open = false;
    attempt += 1;
    heard.close();
    link.onclose();
  }

  const giveUp = (cause) => {
    renewing = false;
    attempt += 1;
    device.gatt.disconnect();
    closed();
    throw cause;
  };

  async function attachAgain() {
    let failed;
    for (const pause of RENEW) {
      await sleep(pause);
      if (!link.open) break;
      try {
        return await attach();
      } catch (cause) {
        failed = cause;
        device.gatt.disconnect();
      }
    }
    throw link.open ? failed : new Error("the Bluetooth connection closed");
  }

  const link = {
    name: device.name ?? "",
    open: true,
    onclose: () => {},
    async write(bytes) {
      for (let at = 0; at < bytes.length; at += PIECE) {
        await limited(put(bytes.slice(at, at + PIECE)), limit.write);
      }
    },
    read: (ms) => heard.next(ms),
    async renew() {
      if (!link.open) throw new Error("the Bluetooth connection closed");
      renewing = true;
      stopListening();
      device.gatt.disconnect();
      await limited(attachAgain(), limit.attach).catch(giveUp);
      renewing = false;
      // It may have broken again before anybody listened for that.
      if (!device.gatt.connected) giveUp(new Error("the Bluetooth connection closed"));
    },
    close() {
      renewing = false;
      device.gatt.disconnect();
      closed();
    },
  };
  device.addEventListener("gattserverdisconnected", () => {
    if (!device.gatt.connected) closed();
  });
  // A device whose name is no adapter's is not even connected to.
  await core
    .ask({ ask: "check", name: link.name })
    .then(() => limited(attach(), limit.attach))
    .catch(giveUp);
  return link;
}
