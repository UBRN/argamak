// The page: connects, asks the core, and shows what came. It judges nothing itself: whether a list is
// whole and why something is missing are the core's words.

import { connect, hasBluetooth } from "./bluetooth.js";
import { canRun, load } from "./core.js";

/** Between two rounds of live values, so that a fast adapter does not keep the phone busy. */
const PAUSE = 400;

const at = (id) => document.getElementById(id);
const problem = at("problem");

let core;
/** The adapter, or `null` for the simulated car. */
let link = null;
/** Counts connections, so that what comes late from an old one is dropped. */
let visit = 0;
/** The round of live values that runs, or `null`. */
let watching = null;

/** What went wrong with the connection. What went wrong with a reading stands in its own list. */
function say(text) {
  problem.textContent = text ?? "";
  problem.hidden = !text;
}

/** One line of a list: what it is, and what came or why nothing did. */
function row(name, value, { unit, wrong, big } = {}) {
  const line = document.createElement("div");
  const [term, detail] = [document.createElement("dt"), document.createElement("dd")];
  term.textContent = name;
  detail.textContent = value;
  if (big) detail.className = "value";
  if (wrong) {
    line.className = "whole";
    detail.className = "wrong";
  }
  if (unit) {
    const small = document.createElement("small");
    small.textContent = unit;
    detail.append(small);
  }
  line.append(term, detail);
  return line;
}

const source = (found) => row("Source", found.source === "simulator" ? "Simulated car, invented values" : link.name);
const notes = (found) => (found.notes ?? []).map((note) => row("Note", note));

function showStatus(found) {
  return [
    source(found),
    row("Adapter", found.adapter),
    found.voltage === null
      ? row("Voltage", found.voltage_reason, { wrong: true })
      : row("Voltage", found.voltage, { unit: "V" }),
    found.car_answers
      ? row("Car", `answers (${found.control_units.join(", ")})`)
      : row("Car", found.car_reason, { wrong: true }),
    ...notes(found),
  ];
}

function showFaults(found) {
  const lists = [
    ["Stored", found.stored],
    ["Pending", found.pending],
    ["Permanent", found.permanent],
  ];
  const lines = lists.flatMap(([name, list]) => {
    const codes = list.codes?.join("  ");
    if (list.ok) return [row(name, codes || "no codes")];
    // Codes of a list that is not whole are shown as that.
    return [row(name, codes ? `not whole: ${codes}. ${list.reason}` : `not known: ${list.reason}`, { wrong: true })];
  });
  return [source(found), ...lines, ...notes(found)];
}

const NAMES = { rpm: "Engine speed", maf: "Air flow", intake_map: "Intake pressure" };
const readable = (name) =>
  NAMES[name] ?? (name[0].toUpperCase() + name.slice(1)).replace(/_b(\d)$/, ", bank $1").replaceAll("_", " ");
const UNITS = { degC: "°C", deg: "°" };

function showLive(found) {
  const given = found.readings.filter((one) => one.state !== "unsupported");
  return [
    source(found),
    ...given.map((one) =>
      one.state === "ok"
        ? row(readable(one.name), Math.round(one.mean * 10) / 10, { unit: UNITS[one.unit] ?? one.unit, big: true })
        : row(readable(one.name), one.reason, { wrong: true }),
    ),
    ...notes(found),
  ];
}

/**
 * Asks, and puts the answer into its list, unless the person has gone on to another car. What the list
 * had before never stays beside a reading that failed: "no codes" would then be about another moment.
 */
async function read(question, into, show) {
  const mine = visit;
  let lines;
  let good = true;
  try {
    lines = show(await core.ask(question, link));
  } catch (cause) {
    lines = [row("Not read", cause.message, { wrong: true })];
    good = false;
  }
  if (mine !== visit) return false;
  at(into).replaceChildren(...lines);
  return good;
}

function watch(run) {
  watching = run;
  at("read-live").textContent = run ? "Stop" : "Start";
  at("read-live").setAttribute("aria-pressed", String(run !== null));
}

async function live() {
  if (watching) return watch(null);
  const mine = {};
  watch(mine);
  while (watching === mine && (await read({ ask: "live", samples: 1 }, "live", showLive))) {
    await new Promise((done) => setTimeout(done, PAUSE));
  }
  if (watching === mine) watch(null);
}

const GONE = "The adapter disconnected. Is it still plugged in, and is the phone near it?";

async function open(next) {
  if (next && !next.open) return say(GONE);
  visit += 1;
  link = next;
  say();
  for (const id of ["status", "faults", "live"]) at(id).replaceChildren();
  watch(null);
  at("start").hidden = true;
  at("car").hidden = false;
  at("leave").textContent = link ? "Disconnect" : "Leave";
  if (link) link.onclose = () => leave(GONE);
  await read({ ask: "status" }, "status", showStatus);
}

function leave(why) {
  const old = link;
  visit += 1;
  link = null;
  watch(null);
  at("start").hidden = false;
  at("car").hidden = true;
  say(why);
  if (!old) return;
  // Going away on purpose is nothing to tell about.
  old.onclose = () => {};
  old.close();
}

/** Keeps a button from being pressed twice while it works. */
const once = (button, work) =>
  button.addEventListener("click", async () => {
    button.disabled = true;
    try {
      await work();
    } finally {
      button.disabled = false;
    }
  });

once(at("connect"), async () => {
  say();
  try {
    await open(await connect(core));
  } catch (cause) {
    // Closing the list of devices is not a mistake.
    if (cause.name !== "NotFoundError") say(cause.message);
  }
});
once(at("simulate"), () => open(null));
once(at("read-faults"), () => {
  at("faults").replaceChildren(row("Reading", "a few seconds"));
  return read({ ask: "faults" }, "faults", showFaults);
});
at("read-live").addEventListener("click", live);
at("leave").addEventListener("click", () => leave());

function cannot(why, buttons) {
  at("cannot").textContent = why;
  at("cannot").hidden = false;
  for (const id of buttons) at(id).disabled = true;
}

if (!canRun()) {
  cannot("This browser is too old for Argamak. It needs Chrome 137 or Safari 27.", ["connect", "simulate"]);
} else {
  if (!isSecureContext) {
    cannot("Browsers give Bluetooth only to pages that come over https. Only the simulator works here.", ["connect"]);
  } else if (!hasBluetooth()) {
    cannot("This browser gives pages no Bluetooth, so only the simulator works here. Use Chrome on Android.", ["connect"]);
  }
  try {
    const file = await fetch("argamak.wasm");
    if (!file.ok) throw new Error(`argamak.wasm did not load (${file.status})`);
    core = await load(await file.arrayBuffer());
  } catch (cause) {
    cannot(`The page did not load whole: ${cause.message}. Load it again.`, ["connect", "simulate"]);
  }
}
