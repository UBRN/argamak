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

Then open `http://localhost:8737` in Chrome. The tests need Node 24 or newer and no browser:

    node --test "web/test/*.test.js"

## How a core that waits works in a page

The core sends a line and waits for the answer. A page must not wait, or it freezes. The browser solves this: it suspends
WebAssembly at the wait and resumes it when the answer is there (JavaScript Promise Integration, in
[Chrome 137](https://v8.dev/blog/jspi) and [Safari 27](https://webkit.org/blog/18325/webkit-features-for-safari-27-0/)).
So the order of requests, the timeouts and the read-only list are the same code as on the command line.

What this took in the core:

- one new link of 60 lines, one clock of 40 lines, and one file with the questions a page can ask;
- about ten changed lines where the core reads the clock or pauses;
- a line at each part that stays out of the page: serial port, command line, MCP, files, and everything that changes a
  setting.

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
is written.

## The app on an iPhone (design, not written)

The app shows the same page and does one thing for it: Bluetooth. It has no screen of its own except the list of devices.
It knows nothing about cars.

**What the page asks of the app**, each a message with one answer (`WKScriptMessageHandlerWithReply`):

| Message | Answer |
|---|---|
| `choose {services}` | shows the devices in range, waits for the person, connects; gives the name and the services |
| `open {service, notify, write, confirmed}` | listens to the adapter |
| `send {line}` | sends one line; answers when it has gone out |
| `renew {}` | closes and connects the same device again |
| `close {}` | lets the adapter go |

**What the app tells the page:** `heard {bytes}` in the order it came, and `closed {reason}` once.

In the page this is one new file beside `bluetooth.js` that makes a link out of these messages. The page takes it when the
app is there, and Web Bluetooth otherwise. Nothing else in the page knows the difference.

**Limits of the app**

1. **Lines, not bytes.** The app has its own copy of the read-only list and refuses every line that is not on it: the fixed
   adapter commands, and the services 01, 02 (frame 0), 03, 06, 07, 09, 0A, 22, 10 01, 10 03 and 19 02 09. The list in the
   core is part of the page, and whoever changes the page on the server changes that list too. This one is out of their
   reach. A test holds both lists against each other.
2. **One address.** Only the published address of the page gets the messages (`WKAppBoundDomains`), in the main frame only.
   Links to other places open in Safari.
3. **One device, chosen by the person,** for one visit. The app never connects by itself.
4. **Only known adapter services.** The app connects through no other service, whatever the page asks for.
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
