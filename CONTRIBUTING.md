# Contributing

Knowing a car is as useful here as knowing Rust. You can help with:

| You have | Do this | Rust needed |
|---|---|---|
| a car and an adapter | send a test report | no |
| a fact about a car | open a "car knowledge" issue, or add a profile ([docs/KNOWLEDGE.md](docs/KNOWLEDGE.md)) | no |
| something that went wrong | open a bug report | no |
| a change to the program | open a pull request | yes |

New here? Start with [docs/TRY.md](docs/TRY.md). It needs no car.

## The licence rule

Argamak is released under the MIT licence, and what you send is released under it too.

**Nothing from GPL, AGPL, Creative Commons non-commercial or unlicensed projects enters this repository.** Do not
copy code, data files, tables or lists from them, and do not copy from MPL or other Creative Commons projects
either. "It is on GitHub" is not a licence.

- Code ported from a permissive project (MIT, Apache-2.0, BSD) keeps its notice in `THIRD_PARTY.md`.
- Every project that code, ideas or facts came from is listed under Sources in the README.
- The README lists a few single facts, such as a module address, seen in projects with other licences and marked
  "facts only". If your source is one of these, say so in the pull request. The maintainer decides before anything
  is merged.
- Zone definitions from PyPSADiag are GPL-2.0. Argamak reads them from your own copy at run time. Never add them,
  or a part of them, here.

## Test reports

No one has tried Argamak on a real car yet. A report that says "it did not connect" already helps.
[docs/FIRST_READ.md](docs/FIRST_READ.md) leads through a first reading over Bluetooth LE. In short:

1. Read [docs/SAFETY.md](docs/SAFETY.md), including the list of cars you should not connect to.
2. Build the program with `cargo build --release`, plug the adapter in with the ignition off, then switch the ignition
   on and leave the engine off. Find the adapter with `./target/release/argamak ports --scan`: a serial adapter has a
   port for `--port`, a Bluetooth LE one a name for `--ble`.
3. Ask for the status first, with your port and the profile of your car (`generic-obd` when it has none):

        ./target/release/argamak --port /dev/cu.X --profile psa-aee2010 status

   If the adapter gives no readable answer, add `--baud 115200`. Go on only if the output says `source: vehicle`,
   a voltage and `car: answers`. Without `--port` or `--ble` it is the simulator that answers.
4. Let Argamak write the report. It tries the standard fault codes and live values, and says what answered and what did
   not, without live values, fault codes or identity data. Name the modules you want to be asked; there is no scan. Each is
   asked what it is and for its fault codes, not for its settings. A module that refuses is a finding too; the option it
   names, `--special-session`, is explained in [docs/SAFETY.md](docs/SAFETY.md#the-special-session):

        ./target/release/argamak --port /dev/cu.X --profile psa-aee2010 report \
            --car "Opel Corsa F" --year 2021 --adapter "name on the adapter" --module bsi

   Add `--record talk.txt` when something fails: the file has the talk with the adapter, without identity data.
5. Read the text, open a "car test report" issue and paste it. Say what you compared it with.

## Privacy

Everything in the repository and its issues is public and hard to take back.

- Never post a VIN, licence plate, serial number, name, address or location.
- Do not use `--show-identity` for output you share.
- Argamak hides identity data by rules that can miss something, so read the text yourself. Check raw hex,
  backup files and file paths that contain your user name.
- A commit carries your name and e-mail address. Use what you are happy to publish; GitHub offers a private
  `noreply` address.

## Changing the code

[docs/DESIGN.md](docs/DESIGN.md) is the contract. Its rules under "Rules that do not change without a new design
decision" are not changed by a pull request: open an issue first.

Before you send a change:

    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
    cargo deny check        # optional here, needs `cargo install cargo-deny`; CI runs it

A change to `web/`, or to what the page uses of the core, also needs `./web/build.sh` and the tests in
[docs/WEB.md](docs/WEB.md).

You need Rust 1.89 or newer. On Debian or Ubuntu also `pkg-config`, `libdbus-1-dev` and `libudev-dev`.

- A bug fix or a change of behaviour starts with a test that fails for that reason. Then make it pass.
- Tests use the simulator and invented data. A test never opens a serial or Bluetooth device.
- One subject per file, names a car owner would recognise, comments that say why. A file stays below about 400 lines
  without its tests.
- The layers point one way (see the README). `tests/layers.rs` fails when one reaches upward.
- An error tells the person what to do next.
- Code outside the tests cannot use `unwrap`, `expect`, `panic!`, plain indexing or unchecked arithmetic: clippy stops it,
  see `src/lib.rs`. A result that is dropped needs a comment that says why.
- No code for features that do not exist yet.

If you have recorded exchanges with real cars, an optional check runs the reading code over them and holds it
against a second reading written from the standards alone (ISO 15765-2, ISO 14229). It takes a folder of `.jsonl` files,
one exchange per line, with `id`, `transport` (`elm327` or `candump`), `request` and `lines`. Who was asked has to be in it
too: `unit_address` for a unit with an address byte, or `tx` and `rx`. A record that names nobody counts only when all that
came is standard OBD. `car` and `model_year` tell the cars of one file apart. The check prints counts and record ids and
never a byte of an answer. Without the variable it passes and says that it was skipped. Such records can name a car's
owner: do not add them here.

    ARGAMAK_RECORDINGS=/path/to/records cargo test --release --test recordings -- --nocapture

## How a change is reviewed

1. CI runs format, lint and tests on macOS and Linux, a build with the oldest supported Rust, and the licence and
   advisory check.
2. A maintainer reads the change: does the test fail without it, is every new source named and allowed, is any
   identity data in it, do the docs still tell the truth.
3. Changes to what may be sent to a car (the guard, adapter commands, links, knowledge files, the list of what is
   never changed) and to what is hidden get the closest reading. Expect questions about the source and about what happens when the reply is damaged or
   never comes.

A car fact is merged as `unverified` until a test report confirms it on a real car.
