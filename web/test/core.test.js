// The Rust core in a JavaScript engine, against its own simulator and against a stand-in for Web
// Bluetooth. Run with `node --test "web/test/*.test.js"`; it needs web/argamak.wasm, which web/build.sh makes.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { connect } from "../bluetooth.js";
import { load } from "../core.js";
import { FakeAdapter } from "./car.js";

const core = await load(await readFile(new URL("../argamak.wasm", import.meta.url)));

/** Connects through a stand-in, as the page does through the browser. */
async function through(how) {
  const adapter = new FakeAdapter(how);
  return { adapter, link: await connect(core, adapter.bluetooth) };
}

test("the simulator answers without a link", async () => {
  const status = await core.ask({ ask: "status" });
  assert.equal(status.source, "simulator");
  assert.equal(status.car_answers, true);
  const faults = await core.ask({ ask: "faults" });
  assert.deepEqual(faults.stored.codes, ["P0171"]);
  const live = await core.ask({ ask: "live", sensors: ["rpm", "coolant_temp"], samples: 3 });
  assert.equal(live.readings[0].count, 3);
});

test("a car behind Web Bluetooth is read by the same core", async () => {
  const { adapter, link } = await through({ delay: 2 });
  const status = await core.ask({ ask: "status" }, link);
  assert.equal(status.source, "vehicle");
  assert.equal(status.adapter, "ELM327 v2.3");
  assert.equal(status.voltage, 12.6);
  assert.deepEqual(status.control_units, ["7E8"]);
  const faults = await core.ask({ ask: "faults" }, link);
  assert.deepEqual(faults.stored.codes, ["P0301", "P0420"]);
  assert.deepEqual(faults.pending.codes, []);
  const live = await core.ask({ ask: "live", sensors: ["rpm", "control_module_voltage"], samples: 2 }, link);
  assert.deepEqual(live.readings.map((one) => one.mean), [800, 12.6]);
  // Short pieces, and nothing but fixed commands and reading.
  assert.ok(adapter.writes.every((length) => length <= 20));
  assert.ok(adapter.sent.every((line) => /^(AT|01|03|07|0A|\(connected)/.test(line)), adapter.sent.join(" "));
});

test("only an adapter is connected, and only through a service that is known", async () => {
  const lamp = new FakeAdapter({ name: "Kitchen lamp" });
  lamp.gatt.connect = () => assert.fail("a lamp is not connected to");
  await assert.rejects(connect(core, lamp.bluetooth), /does not look like/);
  const adapter = new FakeAdapter({ service: "abcd" });
  await assert.rejects(connect(core, adapter.bluetooth), /nothing was written/);
  assert.equal(adapter.gatt.connected, false);
  assert.deepEqual(adapter.sent, ["(connected)"]);
  // The browser shows a page only the services it asked for beforehand.
  assert.ok(adapter.asked.optionalServices.includes("000018f0-0000-1000-8000-00805f9b34fb"));
});

test("a silent car, a silent adapter and a lost link are three different errors", async () => {
  const silent = await through({ answers: { "0100": "NO DATA" } });
  const status = await core.ask({ ask: "status" }, silent.link);
  assert.equal(status.car_answers, false);
  assert.match(status.car_reason, /did not answer/);

  const lost = await through({ closeAt: "03" });
  const faults = await core.ask({ ask: "faults" }, lost.link);
  assert.equal(faults.stored.ok, false);
  assert.match(faults.stored.reason, /connection/);
  assert.equal(lost.link.open, false);
  // Nothing more is sent, and the next question says why.
  assert.equal(lost.adapter.sent.at(-1), "03");
  await assert.rejects(core.ask({ ask: "status" }, lost.link), /connection/);
});

test("nothing more goes over a connection that was left uncertain", async () => {
  const { adapter, link } = await through({ answers: { "03": "STOPPED" } });
  const faults = await core.ask({ ask: "faults" }, link);
  assert.match(faults.pending.reason, /STOPPED/);
  assert.equal(adapter.sent.at(-1), "03");
  let closed = 0;
  link.onclose = () => (closed += 1);
  assert.equal((await core.ask({ ask: "status" }, link)).car_answers, true);
  // The same adapter, without asking the person again, over a new connection.
  assert.deepEqual(adapter.sent.slice(adapter.sent.indexOf("03") + 1).slice(0, 2), ["(connected)", "ATZ"]);
  assert.deepEqual([closed, link.open], [0, true]);
  // What went well is used again.
  await core.ask({ ask: "status" }, link);
  assert.equal(adapter.sent.filter((line) => line === "(connected)").length, 2);

  // An adapter that is gone by then is closed for good.
  await core.ask({ ask: "faults" }, link);
  adapter.gatt.connect = async () => {
    throw new DOMException("out of range", "NetworkError");
  };
  await assert.rejects(core.ask({ ask: "status" }, link), /out of range/);
  assert.deepEqual([closed, link.open], [1, false]);
});

test("a wait ends when its time is over, and the page goes on in the meantime", async () => {
  const { link } = await through({ delay: 1e6 });
  let ticks = 0;
  const clock = setInterval(() => (ticks += 1), 10);
  const started = performance.now();
  await assert.rejects(core.ask({ ask: "status" }, link), /adapter did not answer/);
  clearInterval(clock);
  const seconds = (performance.now() - started) / 1000;
  assert.ok(seconds > 9 && seconds < 15, `${seconds} s for two resets`);
  assert.ok(ticks > 100, `${ticks} ticks`);
});

test("one question at a time goes over a link", async () => {
  const { adapter, link } = await through({ delay: 1 });
  const [status, faults] = await Promise.all([
    core.ask({ ask: "status" }, link),
    core.ask({ ask: "faults" }, link),
  ]);
  assert.equal(status.car_answers, true);
  assert.equal(faults.stored.ok, true);
  // The second conversation starts after the last line of the first.
  assert.equal(adapter.sent.lastIndexOf("ATZ"), adapter.sent.indexOf("0100") + 1);
});

test("a question that makes no sense is an error, and the core goes on", async () => {
  await assert.rejects(core.ask({ ask: "write" }), /not a question/);
  await assert.rejects(core.ask({ ask: "live", sensors: ["boost"], samples: 1 }), /unknown sensor/);
  assert.equal((await core.ask({ ask: "status" })).source, "simulator");
});
