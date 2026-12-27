// A Bluetooth adapter and a car for the tests, without either. It behaves like the browser's Web
// Bluetooth as far as the page uses it, and like an ELM327 as far as Argamak does. It shares no code
// with the program: the answers are written down here. All values are invented.

const uuid = (short) => `0000${short}-0000-1000-8000-00805f9b34fb`;

const VIN = "10 14 49 02 01 54 45 53|21 54 30 30 30 30 30 30|22 30 30 30 30 30 30 31";

/** A test does not wait for an answer that comes too late. */
const later = (then, delay) => setTimeout(then, delay).unref?.();

/** What the car says to each request, one CAN frame after the other. */
const ANSWERS = {
  "0100": "06 41 00 18 18 00 01 00",
  "0120": "06 41 20 00 00 00 01 00",
  "0140": "06 41 40 40 00 00 00 00",
  "0104": "03 41 04 40 00 00 00 00",
  "0105": "03 41 05 5A 00 00 00 00",
  "010C": "04 41 0C 0C 80 00 00 00",
  "010D": "03 41 0D 00 00 00 00 00",
  "0142": "04 41 42 31 38 00 00 00",
  "03": "06 43 02 03 01 04 20 00",
  "07": "02 47 00 00 00 00 00 00",
  "0A": "02 4A 00 00 00 00 00 00",
  "0902": VIN,
};

export class FakeAdapter extends EventTarget {
  /** @param {{name?: string, service?: string, answers?: object, delay?: number, closeAt?: string}} how */
  constructor(how = {}) {
    super();
    this.name = how.name ?? "IOS-Vlink";
    this.service = how.service ?? "18f0";
    this.answers = { ...ANSWERS, ...how.answers };
    this.delay = how.delay ?? 0;
    this.closeAt = how.closeAt;
    /** How long the radio needs to let go. Until then a new connection is the old one, as on Android. */
    this.letGo = how.letGo ?? 0;
    /** What never comes to an end: "write" or "connect". */
    this.hangs = how.hangs;
    this.sent = [];
    this.writes = [];
    this.asked = null;
    this.line = "";
    const device = this;
    this.gatt = {
      connected: false,
      async connect() {
        if (device.hangs === "connect") return new Promise(() => {});
        if (device.closing) {
          device.gatt.connected = true;
          return device.gatt;
        }
        device.gatt.connected = true;
        device.sent.push("(connected)");
        return device.gatt;
      },
      disconnect() {
        if (!device.gatt.connected) return;
        device.gatt.connected = false;
        device.dispatchEvent(new Event("gattserverdisconnected"));
        if (!device.letGo) return;
        device.closing = true;
        setTimeout(() => {
          device.closing = false;
          device.gatt.connected = false;
          device.dispatchEvent(new Event("gattserverdisconnected"));
        }, device.letGo);
      },
      async getPrimaryServices() {
        if (device.closing) await new Promise((done) => setTimeout(done, device.letGo));
        if (!device.gatt.connected) throw new DOMException("GATT server is disconnected", "NetworkError");
        return [device.#primary()];
      },
      async getPrimaryService(wanted) {
        if (device.closing) await new Promise((done) => setTimeout(done, device.letGo));
        if (!device.gatt.connected) throw new DOMException("GATT server is disconnected", "NetworkError");
        if (wanted !== uuid(device.service)) throw new DOMException("no such service", "NotFoundError");
        return device.#primary();
      },
    };
  }

  /** What stands in for `navigator.bluetooth`. */
  get bluetooth() {
    return {
      requestDevice: async (options) => {
        this.asked = options;
        return this;
      },
    };
  }

  #primary() {
    const device = this;
    const can = (names) => ({ notify: false, indicate: false, write: false, writeWithoutResponse: false, ...names });
    this.notifier ??= Object.assign(new EventTarget(), {
      uuid: uuid("2af0"),
      properties: can({ notify: true }),
      listening: false,
      async startNotifications() {
        this.listening = true;
        return this;
      },
    });
    const write = async (bytes) => device.#write(bytes);
    const writer = {
      uuid: uuid("2af1"),
      properties: can({ write: true }),
      writeValueWithResponse: write,
      writeValueWithoutResponse: write,
    };
    const all = [this.notifier, writer];
    return {
      uuid: uuid(this.service),
      getCharacteristics: async () => all,
      getCharacteristic: async (wanted) => all.find((one) => one.uuid === wanted),
    };
  }

  async #write(bytes) {
    if (this.hangs === "write") return new Promise(() => {});
    if (!this.gatt.connected) throw new DOMException("GATT server is disconnected", "NetworkError");
    this.writes.push(bytes.byteLength);
    this.line += new TextDecoder().decode(bytes);
    while (this.line.includes("\r")) {
      const [line, ...rest] = this.line.split("\r");
      this.line = rest.join("\r");
      this.sent.push(line);
      if (line === this.closeAt) return later(() => this.gatt.disconnect(), 1);
      later(() => this.#say(`${this.#answer(line)}\r\r>`), this.delay);
    }
  }

  #answer(line) {
    if (line === "ATZ") return "\r\rELM327 v2.3";
    if (line === "ATRV") return "12.6V";
    if (line.startsWith("AT")) return "OK";
    const frames = this.answers[line];
    if (frames === undefined) return "NO DATA";
    if (!/^[0-9A-F]{2} /.test(frames)) return frames;
    return frames.split("|").map((frame) => `7E8 ${frame} `).join("\r");
  }

  /** In the pieces a notification has room for. */
  #say(text) {
    const bytes = new TextEncoder().encode(text);
    for (let at = 0; at < bytes.length; at += 20) {
      if (!this.gatt.connected || !this.notifier.listening) return;
      const event = new Event("characteristicvaluechanged");
      Object.defineProperty(event, "target", {
        value: { value: new DataView(bytes.slice(at, at + 20).buffer) },
      });
      this.notifier.dispatchEvent(event);
    }
  }
}
