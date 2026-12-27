# The web page, and the app around it on an iPhone

One page for every phone. It holds the Rust core as WebAssembly and does the reading on the phone. It is made of static
files, has no server behind it, and sends nothing away. **It has met the simulator and a stand-in for Bluetooth, and no
real adapter yet.**

    page.js  ->  core.js  ->  argamak.wasm (the core)
                    |
                  a link:  bluetooth.js (Web Bluetooth)  or, later, the app on an iPhone

| Browser | What works |
|---|---|
| Chrome on Android, Chrome on a computer (137 or newer) | everything on the page |
| Safari 27, also on an iPhone | the simulator only: Safari gives pages no Bluetooth |
| the app on an iPhone (iOS 27) | designed below, not written |
| older browsers | the page says that it cannot run |

## Try it

    rustup target add wasm32-unknown-unknown
    ./web/build.sh
    python3 -m http.server 8737 --bind 127.0.0.1 --directory web

Then open `http://localhost:8737` in Chrome on the same computer. Browsers give Bluetooth only to a page from `localhost`
or over https, so the address of the computer in the home network is not enough for a phone. With an Android phone on a
USB cable and debugging allowed, this makes `http://localhost:8737` on the phone lead to the computer:

    adb reverse tcp:8737 tcp:8737

The tests need Node 24 or newer and no browser:

    node --test "web/test/*.test.js"

## How a core that waits works in a page

The core sends a line and waits for the answer. A page must not wait, or it freezes. The browser solves this: it suspends
WebAssembly at the wait and resumes it when the answer is there (JavaScript Promise Integration, in
[Chrome 137](https://v8.dev/blog/jspi) and [Safari 27](https://webkit.org/blog/18325/webkit-features-for-safari-27-0/)).
So the order of requests, the timeouts and the read-only list are the same code as on the command line.

What this took in the core:

- one new link of 60 lines, one clock of 40 lines, and one file with the questions a page can ask;
- about ten changed lines where the core reads the clock or pauses;
- a line at each part that stays out of the page: serial port, command line, MCP, files, and what plans, applies and
  keeps changes. The page has no question that leads to a change.

The other way was to make every function that can wait asynchronous. A rough search by name finds up to 140 of them in 28
files. It would also run in browsers from before 2026. It is not done, because it would change the part that has to be
trusted most, shortly before its first real car.

The core is 1.0 MB, 0.3 MB compressed. Each question sets the adapter up again, which is about ten short commands. For
live values that move smoothly the core will have to keep one conversation open and hand out each value as it comes.

## The link

`core.js` needs an object with these parts, and nothing else of what carries the bytes:

| Part | Meaning |
|---|---|
| `name` | what the adapter calls itself |
| `write(bytes)` | sends one line; fails when it may not have gone out whole |
| `read(ms)` | the next bytes, `null` when the time is over; fails when the connection is closed |
| `renew()` | a new connection to the same adapter, after one that was left uncertain |

The core decides whether a device is an adapter, by its name before it is connected and by its services before anything
is written. A link never waits for ever: each piece of a write has three seconds, a connection 45, because a person may have to accept a
pairing. A connection that was left uncertain is made again before the next question.

## The app on an iPhone (design, not written)

The app shows the same page and does one thing for it: Bluetooth. It has no screen of its own except the list of devices.
It knows nothing about cars.

**What the page asks of the app**, each a message with one answer (`WKScriptMessageHandlerWithReply`):

| Message | Answer |
|---|---|
| `choose {services}` | shows the devices whose name is an adapter's, waits for the person, connects; gives `{name, services}` |
| `open {service, notify, write, confirmed}` | listens to the adapter; gives `{connection}`, a number that is new each time |
| `send {connection, line}` | sends one line and the return behind it; answers when it has gone out |
| `renew {}` | closes, connects the same device again and listens; gives the new `{connection}` |
| `close {}` | lets the adapter go |

A message that fails is answered with an error in words that a person can act on. The app ends a `send` after three
seconds and every other message but `choose` after 45.

**What the app tells the page:** `heard {connection, bytes}` in the order it came, with the bytes as base64, and
`closed {connection, reason}` once. The page drops what has an older number: it belongs to an answer that nobody waits
for any more.

In the page this is one new file beside `bluetooth.js` that makes a link out of these messages. The page takes it when the
app is there, and Web Bluetooth otherwise. Nothing else in the page knows the difference.

**Limits of the app**

1. **Lines, not bytes, and only those the page needs.** The app has a list of its own and refuses every other line. For the
   page as it is these are the fixed adapter commands without an address (`ATSH` and `ATCRA` are not among them), and the
   services 01, 03, 07 and 0A. A full reading adds 02 (frame 0), 06 and 09. Modules need an address, and then the app has to
   know which address goes with which identifiers: reading any identifier on any module is what
   [DESIGN.md](DESIGN.md) rules out. The list in the core is part of the page, and whoever changes the page on the server
   changes that list too. The one in the app is out of their reach. A test holds both against each other.
2. **Only adapters.** The rule for names is checked by the app before it connects, and it uses no service but the known
   ones, whatever the page asks for.
3. **One address.** Only the published address of the page gets the messages, in the main frame only: `WKAppBoundDomains` in
   the app's settings together with `limitsNavigationsToAppBoundDomains` on the web view. Other links open in Safari.
4. **One device, chosen by the person,** for one visit. The app never connects by itself.
5. **Nothing is kept and nothing is sent.** No analytics, no log of lines, no network of its own beside loading the page.
6. **Only while it is on the screen.** In the background it closes the connection. A reading that was cut off says so.

**To find out on a phone before writing more than a trial**

- Whether the web view of iOS 27 suspends WebAssembly as Safari 27 does. Without that the page does not run there. The way
  out is the asynchronous core above.
- How long one `send` and its answer take through the messages.
- Whether the 2S shows itself and pairs as `IOS-Vlink`, and which services it offers.
- Whether the App Store takes an app that is a page with Bluetooth. Its rules ask for more than a web page in a frame
  (guideline 4.2).

On Android there is no second list: Chrome gives the bytes to the page, so the page itself has to be protected there. It
loads its own files only and can talk to no other place; the address it is served from has to be guarded like a release.
