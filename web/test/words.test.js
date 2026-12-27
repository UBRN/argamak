// What the page says about fault codes. It needs no core: the lists are written down here.

import assert from "node:assert/strict";
import { test } from "node:test";
import { faultLines } from "../words.js";

const NONE = { ok: true, codes: [], seen_once: [], readings: 2, reason: null };

/** The line for one list of stored codes. */
const stored = (list) => faultLines({ stored: { ...NONE, ...list }, pending: NONE, permanent: NONE })[0];

test("a list that two readings gave is shown as it is", () => {
  assert.deepEqual(faultLines({ stored: { ...NONE, codes: ["P0301", "P0420"] }, pending: NONE, permanent: NONE }), [
    { name: "Stored", text: "P0301  P0420", wrong: false },
    { name: "Pending", text: "no codes", wrong: false },
    { name: "Permanent", text: "no codes", wrong: false },
  ]);
});

test("a code that two readings did not give is shown as that, with the reason", () => {
  const reason = "control unit 7E8: no two of 3 readings are the same";
  // Also with one reading and with none: it may have come outside of them.
  for (const readings of [3, 1, 0]) {
    assert.deepEqual(stored({ ok: false, codes: null, seen_once: ["P0171", "P0420"], readings, reason }), {
      name: "Stored",
      text: `not known, but P0171  P0420, seen, though not in two readings. ${reason}`,
      wrong: true,
    });
  }
});

test("codes that are sure and codes that came once are kept apart", () => {
  const reason = "control unit 7E8: only one of 3 readings has all codes";
  const line = stored({ ok: false, codes: ["P0301"], seen_once: ["P0420"], readings: 3, reason });
  assert.equal(line.text, `not whole: P0301, and P0420, seen, though not in two readings. ${reason}`);
  assert.equal(line.wrong, true);
});

test("a list that is not known is never empty words", () => {
  const reason = "control unit 7E8 did not answer";
  assert.equal(stored({ ok: false, codes: null, reason }).text, `not known: ${reason}`);
  assert.equal(stored({ ok: false, codes: ["P0301"], reason }).text, `not whole: P0301. ${reason}`);
});
