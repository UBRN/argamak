// What the page says about the lists of fault codes. Whether one is whole, and why not, are the core's words.

/** How the codes in `seen_once` are spoken of, as on the command line. */
const SEEN_ONCE = "seen, though not in two readings";

function faultText({ ok, codes, seen_once, reason }) {
  const sure = codes?.join("  ");
  if (ok) return sure || "no codes";
  const once = seen_once.length ? `${seen_once.join("  ")}, ${SEEN_ONCE}` : "";
  if (sure) return `not whole: ${sure}${once && `, and ${once}`}. ${reason}`;
  return once ? `not known, but ${once}. ${reason}` : `not known: ${reason}`;
}

/** One line for each list. `wrong` tells that the list is not known to be whole. */
export const faultLines = (found) =>
  [
    ["Stored", found.stored],
    ["Pending", found.pending],
    ["Permanent", found.permanent],
  ].map(([name, list]) => ({ name, text: faultText(list), wrong: !list.ok }));
