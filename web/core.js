// Runs the Rust core in the page. The core is the same one the command line uses: it sends a line and
// waits for the answer. While it waits, WebAssembly is suspended and the page goes on (JavaScript
// Promise Integration: Chrome 137, Safari 27).
//
// A link is an object with
//   name            what the adapter is called
//   write(bytes)    sends them; a promise that fails when they may not have gone out
//   read(ms)        a promise of the next bytes; `null` when the time is over; fails when it is closed
//   renew()         a new connection to the same adapter; asked for when the one before it cannot be trusted
// `bluetooth.js` makes one. An app around the page can give another.

/** Whether this browser can run the core. */
export const canRun = () => typeof WebAssembly === "object" && "Suspending" in WebAssembly;

/** An error that the core gave, in its own words. */
export class CoreError extends Error {
  /** @param {{source: string, error: string}} failure */
  constructor({ source, error }) {
    super(error);
    this.name = "CoreError";
    this.source = source;
  }
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** @param {WebAssembly.Module | BufferSource} compiled */
export async function load(compiled) {
  const module = compiled instanceof WebAssembly.Module ? compiled : await WebAssembly.compile(compiled);

  /** Links whose adapter may still be busy with something, or have lost its settings. */
  const uncertain = new WeakSet();

  /** One question in an instance of its own, so that nothing is left over from the one before. */
  async function run(question, link) {
    const text = new TextEncoder().encode(JSON.stringify(question));
    if (link && uncertain.has(link)) {
      await link.renew();
      uncertain.delete(link);
    }
    let answer = "";
    let heard = new Uint8Array();
    let memory;
    const bytes = (at, length) => new Uint8Array(memory.buffer, at, length);
    const door = {
      clock: () => performance.timeOrigin + performance.now(),
      pause: new WebAssembly.Suspending(sleep),
      question: (into) => bytes(into, text.length).set(text),
      answer: (at, length) => {
        answer = new TextDecoder().decode(bytes(at, length));
      },
      send: new WebAssembly.Suspending(async (at, length) => {
        try {
          // A copy: the browser may send it after the core has gone on.
          await link.write(bytes(at, length).slice());
          return 0;
        } catch (cause) {
          console.warn(`not sent: ${cause.message}`);
          return 1;
        }
      }),
      wait: new WebAssembly.Suspending(async (ms) => {
        try {
          heard = (await link.read(ms)) ?? new Uint8Array();
          return heard.length;
        } catch (cause) {
          console.warn(`nothing more to hear: ${cause.message}`);
          return -1;
        }
      }),
      give_up: () => uncertain.add(link),
      take: (into) => bytes(into, heard.length).set(heard),
    };
    const instance = await WebAssembly.instantiate(module, { argamak: door });
    memory = instance.exports.memory;
    await WebAssembly.promising(instance.exports.ask)(text.length);
    const found = JSON.parse(answer);
    if (typeof found.error === "string") throw new CoreError(found);
    return found;
  }

  /** The last question of each link. */
  const last = new WeakMap();
  return {
    /**
     * Asks the core. Without a link the simulated car answers. A link takes one question at a time: the
     * next one waits until this one is answered.
     */
    ask(question, link) {
      if (!link) return run(question);
      const asked = async () => {
        try {
          return await run({ ...question, adapter: link.name }, link);
        } catch (cause) {
          // A core that broke did not say in what state it left the adapter.
          if (!(cause instanceof CoreError)) uncertain.add(link);
          throw cause;
        }
      };
      const found = (last.get(link) ?? Promise.resolve()).then(asked);
      last.set(
        link,
        found.catch(() => {}),
      );
      return found;
    },
  };
}
