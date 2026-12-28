# Try Argamak in two minutes, without a car

Everything on this page runs against a simulator built into the program. You need no adapter and no car, and no
command here opens a serial port or Bluetooth. All values are invented.

Argamak has never been tried on a real car or adapter.

## 1. Build it

You need [Rust](https://rustup.rs), version 1.89 or newer. On Linux (not tried yet) you also need the D-Bus and
udev development files; on Debian or Ubuntu:

    sudo apt install pkg-config libdbus-1-dev libudev-dev

Then, in the folder with the source:

    cargo build --release

The first build downloads the dependencies and can take a few minutes. The two minutes start after it.

## 2. Ask the car how it is

    ./target/release/argamak status

    source: simulator
    profile: generic-obd
    adapter: ELM327 v1.5
    control units: 7E8
    voltage: 12.4 V
    car: answers (ISO 15765-4 CAN, 11-bit, 500 kbit/s)

`source: simulator` is on every result, so invented data cannot be mistaken for your car.

## 3. Fault codes and live values

    ./target/release/argamak dtc

    source: simulator
    stored: P0171
    pending: no codes
    permanent: no codes

    ./target/release/argamak live rpm coolant_temp --samples 5

    source: simulator
    rpm [7E8]: mean 805.6 rpm (min 800, max 810, count 5)
    coolant_temp [7E8]: mean 83 degC (min 83, max 83, count 5)

`7E8` is the control unit that answered, here the engine. A list of fault codes is shown like this only when two separate
readings agreed.

## 4. Look inside one module

A profile describes a family of cars. This one reads the codes of the brake module of a PSA car:

    ./target/release/argamak --profile psa-aee2010 dtc --module abs

    source: simulator
    profile: psa-aee2010, module: abs, session: default, status mask 09
    C1234-56 (52 34 56): active now, stored (status 09)
    U0100-00 (C1 00 00): stored (status 08)

Above the result stands one more line: the brakes are a unit for safety, so their list is read twice at most.

And the settings of the multimedia unit, with the small invented definitions that come with the source:

    ./target/release/argamak --profile psa-aee2010 --zones-dir tests/fixtures/zones zones ivi

    source: simulator
    profile: psa-aee2010, module: ivi, session: default
    definitions: RCC.json, chosen by identification
    A001 Menu colour [default]
      raw: 01
      Menu colour: Blue
    A002 Phone mirroring [default]
      raw: 00
      Phone mirroring: false
    F18C Unit serial [default]
      hidden: may identify the car or a person (--show-identity shows it)
    note: profile psa-aee2010 is unverified: its decoded values have not been confirmed on a car by this project; check them against the car

Try the body computer too. It refuses two zones and stays silent on another, so you can see how Argamak says that it
does not know:

    ./target/release/argamak --profile psa-aee2010 --zones-dir tests/fixtures/zones zones bsi

One of the two, B001, is given in a special diagnostic session only. Argamak does not open that by itself; you allow it for
this unit:

    ./target/release/argamak --profile psa-aee2010 --zones-dir tests/fixtures/zones --special-session bsi zones bsi

Both commands end with the exit status 3, because a part could not be read ([README](../README.md#exit-status)).

Without `--zones-dir`, and without `ARGAMAK_ZONES_DIR` in its place, this command stops: the definitions also say which zones there are.

## 5. Change a setting, and take it back

Settings can be changed in the simulator only. First a plan, which changes nothing:

    ./target/release/argamak --profile psa-aee2010 plan bsi 2327 welcome_light on

    source: simulator
    profile: psa-aee2010, module: bsi
    zone 2327, welcome_light: off -> on
    bytes: 00 -> 01
    the extended session of bsi is opened for this; it changes nothing by itself and ends by itself
    nothing was changed. To change it, a person runs this in a terminal before ...:
      argamak apply bsi-...-2327

Run the `apply` line it printed, with `./target/release/` in front. It shows the plan again, says what cannot be
promised, and asks you to type `change zone 2327 welcome_light to on`. Afterwards it says what the unit holds.

Take it back with `./target/release/argamak undo`. Look at the snapshots that were kept with
`./target/release/argamak restore`. `./target/release/argamak --profile psa-aee2010 profiles` lists
the other settings.

## 6. Let an assistant read it

Argamak is also an MCP server. Add it to your client, still on the simulator:

    claude mcp add argamak -- "$PWD/target/release/argamak" mcp --profile psa-aee2010
    codex mcp add argamak -- "$PWD/target/release/argamak" mcp --profile psa-aee2010

Then ask: "What fault codes does the car have?" The answer should name the simulator. A client cannot switch the
server to a real car. It can plan a change of the simulated car, but not make it: that is up to you, in a terminal.

## Next

- Which cars and commands there are: `./target/release/argamak profiles` and `--help`, or the [README](../README.md).
- Before you plug an adapter into a car: [SAFETY.md](SAFETY.md).
- To add a car: [KNOWLEDGE.md](KNOWLEDGE.md).
