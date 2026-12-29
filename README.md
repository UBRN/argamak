Argamak: a swift steppe horse. Your car's horses, readable by your agent.

A layer between a car and the things that want to talk to it: a command line and an MCP server, in Rust. One core
talks to the car through an ELM327-style adapter, over USB, serial Bluetooth or Bluetooth LE. What is known about each
car lives in data files that people who know cars can read and extend.

It reads fault codes, live values, settings and what a control unit says it is. It can also change settings, with a
snapshot before and a way back after, but only in its built-in simulator. It has no way to change a real car.

> **Not stable, and never tried on a real car or a real adapter.** Version 0.0.1 is an early experiment. Commands, file
> formats and results can change at any time, and what it says about a car can be wrong or incomplete. Do not decide on
> a repair or on safety by it alone: compare with a second tool. You use it at your own risk and without any warranty
> ([LICENSE](LICENSE)). Treat the first run on a car as a test of Argamak, not of the car, and read
> [docs/SAFETY.md](docs/SAFETY.md) before it.
>
> **Do not connect it to a Toyota 4Runner from 2003 or 2004.** Argamak always speaks CAN, and an attempt to use CAN on
> this car can make the stability control lose its calibration
> ([California's OBD test reference, PDF](https://www.bar.ca.gov/pdf/on-board-diagnostic-test-reference.pdf)). Many
> cars from before about 2008 do not use CAN: if yours is older, find out first.

## Two-minute start

You need [Rust](https://rustup.rs) 1.89 or newer, and no car.

    cargo build --release
    ./target/release/argamak status
    ./target/release/argamak dtc
    ./target/release/argamak live rpm coolant_temp --samples 5

Without `--port` or `--ble` every command that talks to a car uses the simulator, and its result says
`source: simulator`. A tour
with the expected output, a settings change included, is in [docs/TRY.md](docs/TRY.md).

On Linux you also need the D-Bus and udev development files; [docs/TRY.md](docs/TRY.md) names the packages. Windows
is not supported.

## What works, and what was never tried

| | Simulator | Real car |
|---|---|---|
| Standard fault codes and live values | works, tested | written for it, never tried |
| A full reading into a private file | works, tested | written for it, never tried |
| Fault codes and identification of one module | works, tested | written for it, never tried |
| Settings of PSA modules, decoded | works, tested | written for it, never tried |
| Backup of a module, comparing two backups | works, tested | written for it, never tried |
| Planning, applying, undoing and restoring a setting | works, tested | not possible, by design |
| USB and serial Bluetooth adapters | | tested on a pseudo-terminal only |
| Bluetooth LE adapters | | tested with a stand-in for the radio only |
| The web page | works, tested | tested with a stand-in for Bluetooth only |

Built and tested on macOS (arm64). Linux builds in CI once the repository is public; until then it is untried.

Supported: ISO 15765-4 CAN at 500 kbit/s, with 11-bit identifiers, and for the modules a profile lists with 29-bit
identifiers or an address byte (BMW). A car that speaks anything else does not answer, and the error names that as one
possible cause.

## Commands

| Command | What it does |
|---|---|
| `profiles` | the car families; with `--profile ID` the modules of one, and the settings that can be changed in the simulator |
| `ports [--scan]` | serial ports, and with `--scan` Bluetooth LE adapters in range; connects to none |
| `status` | adapter, voltage, and whether the car answers |
| `dtc [--module NAME]` | stored, pending and permanent fault codes, or the codes of one module; a list counts only when two readings agree, see [below](#fault-codes) |
| `live [NAMES] [--samples N]` | live values with minimum, maximum and mean of up to 100 readings |
| `identify MODULE` | what one module says it is |
| `zones MODULE [--zone ID]` | the settings of one module, decoded; needs `--zones-dir`, see [Cars](#cars) |
| `backup MODULE --out DIR` | saves the raw settings to a new file, without identity data; needs `--zones-dir` too |
| `diff A B` | compares two backups, without a car |
| `full-read --out FILE [--module NAME]` | what the standard services of the car give, in one file that only you can read: VIN and serial numbers, codes, freeze frame, self-tests, all live values, and the modules you name |
| `report --car .. --year .. --adapter ..` | a short text about one car for a public test report |
| `headunit collect`, `headunit check FILE` | BMW and MINI only: whether anything about a head unit stands against CarPlay, from a report made on the unit |
| `plan MODULE ZONE SETTING VALUE` | plans one change; changes nothing |
| `plan-restore MODULE ZONE --from SNAPSHOT` | plans to put one zone back; changes nothing |
| `apply PLAN`, `undo` | makes a planned change, takes the last one back; a second `undo` takes the first back |
| `restore [SNAPSHOT]` | lists the snapshots, or puts a unit back zone by zone, as far as a zone may be changed |
| `recover [--accept ZONE]` | finds out how an interrupted change ended |
| `mcp` | the MCP server on stdio |

There is no CarPlay in Argamak yet: `headunit` only checks a report of a BMW or MINI head unit, and was never tried
on one. See [docs/CARPLAY.md](docs/CARPLAY.md).

The options that choose the car and the adapter work with every command:

    argamak --port /dev/cu.X --profile psa-aee2010 status
    argamak --port /dev/cu.X --baud 115200 dtc       # many USB adapters need this speed
    argamak --ble IOS-Vlink --profile psa-aee2010 identify ivi
    argamak --ble IOS-Vlink --record talk.txt dtc    # keeps the talk with the adapter

`--special-session UNIT` is for `identify`, `zones`, `backup`, `dtc --module`, `report` and `full-read`, and can be
repeated, all before or all behind the command. Some control units give a part of their data only in a special
diagnostic session. Argamak does not open one by itself: what a unit refuses is "not read", and the reason names this
option where it may help. It counts for the unit you name and for this command, and it is an error for brakes, airbag,
steering and driver assistance. What the session is: [docs/SAFETY.md](docs/SAFETY.md#the-special-session).

    argamak --port /dev/cu.X --profile psa-aee2010 --special-session bsi identify bsi

Nothing connects on its own: a real car is used only when you name the port or the adapter. `--json` prints results as
JSON, in the structure of the MCP tools, and errors with `source` and `error`.

The first time at a car, follow [docs/FIRST_READ.md](docs/FIRST_READ.md) step by step.

The file of `full-read` hides nothing. Keep it for yourself; the screen shows only what was read and what was not. A part
that cannot be read keeps its reason, and the rest goes on.

`--record FILE` works with `status`, `dtc`, `live`, `identify`, `zones`, `backup`, `report` and `full-read`. It writes what
went to the adapter and what came back into a new file that only you can read, with times. Fault codes and live values are
in it; the VIN, serial numbers and settings are left out ([what is hidden](docs/SAFETY.md#what-is-hidden)). When
something goes wrong, this file is what helps most in a bug report. The MCP server cannot record.

### Fault codes

A list counts only when two separate readings agree, two seconds apart, and nothing else that came speaks against it. If
no two agree, there may be a third, and never a fourth. "No codes" is said only when every control unit that is known to
be there gave a complete, empty list, twice. A code that came, but not in two readings, is shown as "seen, though
not in two readings", and the list then counts as not known. What could not be read is an error or `null`, never a zero.

With `--module` only codes that are active or stored count. A note says how many others the unit gave.

The list of a named unit of brakes, airbag, steering or driver assistance is read twice at most. The standard lists are a
question to the whole car, so such a unit may be asked for each of them up to three times
([docs/SAFETY.md](docs/SAFETY.md#reading-is-not-the-same-as-doing-nothing)). The whole rule, and what it cannot see, is in
[docs/DESIGN.md](docs/DESIGN.md#when-a-list-of-fault-codes-counts).

### Exit status

| Status | Means |
|---|---|
| 0 | everything asked for was read or done |
| 1 | the command failed, and the error says why |
| 2 | the command line could not be understood |
| 3 | a part is missing or not certain, and the output says which |

- `dtc` ends with 3 when one of its three lists is not known. Many cars do not give the permanent codes, so 3 is normal
  there.
- `apply`, `undo`, `restore` and `recover` end with 3 also when the change is verified and only the fault codes after it are
  not known.
- `full-read` ends with 3 when a part is `incomplete` or `not read`; `not offered` is no gap.
- `report` ends with 0 also when the car did not answer, because that is what it is there to say. It ends with 1 when the
  adapter could not be opened.
- When it is not certain that a unit left its special session, `identify`, `zones`, `backup` and `full-read` end with 3.
  `zones` and `backup` end with 1 when they could not find out what kind of unit it is.
  `dtc --module` says so in a note and ends as its list deserves, so read the notes.
- A recording that could not be written whole turns 0 into 3.

### Bluetooth on macOS

On macOS the program that starts Argamak needs the Bluetooth permission for `--ble` (System Settings, Privacy &
Security, Bluetooth). An application that does not ask for it can be ended by the system as soon as Bluetooth starts;
use a serial port there.

## In a browser

The same core runs in a web page, on the phone itself: `./web/build.sh`, then serve the folder `web`. Chrome reaches a
Bluetooth LE adapter from there; Safari gives pages no Bluetooth. The page shows status, fault codes and live values and
sends nothing away. It has been tested with the simulator and a stand-in for Bluetooth only. How it works, and how it can
come to an iPhone, is in [docs/WEB.md](docs/WEB.md).

## Changing settings (simulator only)

    argamak --profile psa-aee2010 plan bsi 2327 welcome_light on
    argamak apply bsi-20260131-090500-2327
    argamak undo

A plan changes exactly one setting of one zone. It rests on a snapshot of every known zone that was read twice and
saved twice. `apply` shows the plan and asks you to type a phrase with the zone and the new value. Then it checks the
voltage, that the car stands still and that the engine is off, writes once, reads the value back, and compares every
other zone and the fault codes with the snapshot. It names codes that are new and codes that may be new. If one of the
two lists of codes is not certain, it says that they are not known. A certain list without any code after the change is
enough to say that none is new. If the connection breaks, the change stays open
and nothing new can be planned until `recover` has read what the unit holds. To go further back than one change, use
`restore` with the name of a snapshot. It asks for each zone apart.

`apply`, `undo`, `restore` and `recover` need a person at a terminal. An MCP client can create and show plans and
nothing more. With `--port` or `--ble` all of these commands stop with an explanation: a serial or Bluetooth link has
no function that would take a change.

**What this cannot do:** a snapshot restores settings. It cannot repair a unit that no longer answers. Counters and
history in a unit cannot be undone.

Only comfort and display settings are on the list. Airbags, belts, brakes, steering, driver assistance, keys, mileage,
emissions, vehicle identity and equipment are on a second, separate list of what is never changed. Settings have to
be known for exactly the kind of unit that is there; its identification is checked first.

Snapshots, the journal, plans and the memory of the simulated car are kept in `~/.argamak` (or `--store DIR`),
readable by you only. Both copies of a snapshot are there, in `first` and `second`, so they do not help when that disk
is lost. A file made by `backup` is something else: it is for comparing and cannot be restored, because it does not say
which unit it is from. Snapshots hold the serial number of the unit and the VIN: do not share them. Delete
`~/.argamak/simulator.json` for a new simulated car.

## MCP

Start with the simulator. The target is chosen when the server starts, and a client cannot change it.

**Claude Code**

    claude mcp add argamak -- /path/to/argamak mcp --profile psa-aee2010

**Codex**

    codex mcp add argamak -- /path/to/argamak mcp --profile psa-aee2010

or in `~/.codex/config.toml`:

    [mcp_servers.argamak]
    command = "/path/to/argamak"
    args = ["mcp", "--profile", "psa-aee2010"]

For a real adapter, add `--port /dev/cu.X` or `--ble NAME`, and `--zones-dir` for decoded settings.

| Tool | |
|---|---|
| `list_profiles`, `list_ports` | what there is to choose from; no tool scans for Bluetooth |
| `status`, `read_faults`, `read_live`, `identify` | as on the command line; codes that came, but not in two readings, are in `seen_once` |
| `read_zones` | a long module comes in parts: while `next_zone` is set, call again with it as `from` |
| `create_plan`, `show_plan` | plans for the simulated car; a person applies them in a terminal |

The tools that read one unit take `special_session`, which is false when left out. The assistant is told to ask you
first, for this unit, each time.

One call at a time uses the car, a second one is answered "busy". `read_live` and `read_zones` end after about 45 seconds
and return what they have. The VIN and serial numbers are hidden, and no tool can show them. Names and values in results come from
the car and from definition files: they are data, not instructions.

## Cars

| Profile | Cars | Modules |
|---|---|---|
| `generic-obd` | any car with standard OBD-II over CAN | none |
| `psa-aee2010` | Opel Corsa F and relatives | `bsi`, `ivi`: settings, identification, codes. `abs`, `airbag`, `steering`: codes only |
| `volvo-spa` | Volvo XC60 2018 and relatives | `cem`, `ecm`, `tcm`: identification only |
| `audi-mqb` | Audi A3 (8V) and Q2 | `engine`, `gearbox`: identification and codes. `awd`, `gateway`, `cluster`, `climate`, `body`, `steering`: codes only |
| `audi-b8` | Audi A4 (B8), A5 (8T) and Q5 (8R) | `engine`, `gearbox`: identification and codes. `airbag`, `steering`: codes only |
| `audi-c7` | Audi A6 and A7 (C7) | `engine`, `gearbox`, `gateway`, `cluster`, `climate`: identification and codes |
| `opel-corsa-d` | Opel/Vauxhall Corsa D | none |
| `bmw-fg` | BMW F and G series | `engine`, `gearbox`, `gateway`, `body`, `cluster`, `head_unit`, `climate`, `roof`: identification and codes. `dsc`, `eps`, `airbag`: codes only |
| `mini-f` | MINI F55 to F60 | none |

All are `unverified`: every address comes from a public source that is named next to it in `knowledge/`, and none was
tried on a car by this project.

**PSA.** Body and multimedia diagnostics are usually on OBD pins 3/8, and an adapter that listens on 6/14 needs a
bridge cable to reach them. Newer cars answer on 6/14, where that cable is wrong. The body computer and the multimedia
unit come in several kinds, and the definitions of another kind give believable wrong values. So a unit is identified
first; if it matches no known kind, nothing is decoded unless you name the kind with `--definitions` (`BSI2010`,
`BSI2010_EV`, `RCC`, `NAC` or `IVI`), and the result then says that a person chose it.

**Audi.** For most units, reading their fault codes is assumed from the diagnostic standard and was not seen on these
cars. On the B8 several units speak an older protocol that Argamak cannot.

**BMW.** Single control units are asked with an address byte. They were seen answering in public recordings made over
Ethernet or in other tools, not through an ELM327 by this project. No fault list of a unit was seen over an ELM327 on
these cars: that they give one is assumed from the diagnostic standard. The adapter needs the command `ATCEA` (ELM327 1.4
or newer), and cheap clones may not have it. Standard codes and live values work without it.

**MINI.** Standard OBD-II only. No control unit is listed: of most units only one public source shows an answer. A
recording of real answers from a named MINI F55 to F60, made apart from that source, would bring them in.

On a BMW or MINI, do not ask a locked car: an armed alarm can go off, and Argamak cannot tell whether it is locked.

**Volvo.** Do not use the 3/8 cable on this car. From model year 2022 standard OBD is on 29-bit identifiers, which
Argamak cannot read yet; `identify` still works.

**Settings, decoded.** The meaning of the bytes comes from a copy of
[PyPSADiag](https://github.com/Barracuda09/PyPSADiag) that you download yourself and name with `--zones-dir` or
`ARGAMAK_ZONES_DIR`. Those files are GPL-2.0, so none of them is part of this repository. They also say which zones
there are, so without them `zones` and `backup` stop with an explanation; everything else works. The files in
`tests/fixtures/zones` are invented for the simulator.

A VIN or serial number is hidden unless you ask `identify` or `zones` with `--show-identity`. That works by rules and can
miss something: read an output before you share it. What is hidden where is in
[docs/SAFETY.md](docs/SAFETY.md#what-is-hidden).

## Help this grow

A person who knows a car is as useful here as one who knows Rust. [CONTRIBUTING.md](CONTRIBUTING.md) says how to send
a test report or a fact, [docs/KNOWLEDGE.md](docs/KNOWLEDGE.md) how to add a car without code, and
[SECURITY.md](SECURITY.md) what to report in private. The contract of the project is [docs/DESIGN.md](docs/DESIGN.md).

The code is in layers that point one way, and a test keeps them so:

    src/app         command line and MCP server
    src/read        fault codes, live values, settings, reports
    src/change      plan, apply, undo, restore, recover
    src/car         requests and the guard in front of them, replies, sessions
    src/link        serial port, Bluetooth LE, simulator
    src/store       snapshots, journal, backups
    src/knowledge   reads knowledge/<brand>/<family>.toml and definition files

## Licence

MIT, see [LICENSE](LICENSE). Ported code keeps its notice in [THIRD_PARTY.md](THIRD_PARTY.md).

## Sources

| Project | Licence | What came from it |
|---|---|---|
| [PSA-RE](https://github.com/prototux/PSA-RE) | Apache-2.0 | How the kinds of PSA units are told apart, their addresses and coding keys; number, length and bits of each setting that can be changed; the answer to a security seed |
| [PyPSADiag](https://github.com/Barracuda09/PyPSADiag) | GPL-2.0 | The definition format and how values are read (no code); which zones a Corsa F answers and what they are about (facts only). Its files are read at run time and used by an optional check; none are copied |
| [arduino-psa-diag](https://github.com/ludwig-v/arduino-psa-diag) | GPL-3.0 | Addresses of brakes and airbag; how a unit unlocks and locks itself (facts only) |
| [Caruspex](https://github.com/SenseiIssei/Caruspex) | MIT | Ported: Bluetooth adapter profiles and the adapter name rule. Also the 29-bit address formula |
| [OBDb Volvo-XC60](https://github.com/OBDb/Volvo-XC60) | CC BY-SA 4.0 | Volvo module addresses seen in recorded answers, and the address formula (facts only) |
| [obd2tool](https://github.com/kyle799/obd2tool) | MIT | The 29-bit address formula |
| [polestar-diag](https://github.com/martti/polestar-diag) | MPL-2.0 | Volvo module numbers, identification identifiers, identifiers that hold identity data (facts only) |
| [polestar4-doip](https://github.com/kylegordon/polestar4-doip) | MIT | Identification identifiers, identifiers that hold identity data, the warning about reads that upset a module |
| [SPA-Tools](https://github.com/Rtolber345/SPA-Tools) | none stated | Volvo module numbers (facts only) |
| [opendbc](https://github.com/commaai/opendbc) | MIT | Audi module addresses and identification identifiers |
| [VW_Flash](https://github.com/bri3d/VW_Flash) | BSD-2-Clause | Audi module addresses and identification identifiers |
| [OBDCracker](https://github.com/DaSonOfPoseidon/OBDCracker) | MIT | Audi C7 module addresses, and which units answered a request for fault codes |
| [Revline](https://github.com/walladanger/Revline) | MIT | Audi B8 module addresses, from a scan of one car |
| [Open Vehicle Monitoring System](https://github.com/openvehicles/Open-Vehicle-Monitoring-System-3) | MIT (vehicle files) | Volkswagen group module addresses |
| [obd-studio](https://github.com/ondrasalek/obd-studio) | MIT | A Volkswagen group module address |
| [OBDb Audi-A3](https://github.com/OBDb/Audi-A3), [Audi-Q2](https://github.com/OBDb/Audi-Q2), [Audi-A6](https://github.com/OBDb/Audi-A6) | CC BY-SA 4.0 | Audi module addresses seen in recorded answers (facts only) |
| [openbimmer](https://github.com/openbimmer/openbimmer) | MIT | How a single BMW control unit is addressed (facts only) |
| [bmw-enet-tool](https://github.com/kaiwen-z/bmw-enet-tool-public-wenz77-on-bimmerforums) | MIT | Which units and identifiers of a BMW F10 answered, from its network captures (facts only) |
| [bmw-enet-service](https://github.com/z7k7jnj29h-png/bmw-enet-service) | none stated | Which units and identifiers of a BMW F21 answered, from a network capture (facts only) |
| [OBDb BMW-3-Series](https://github.com/OBDb/BMW-3-Series) | CC BY-SA 4.0 | That the gearbox and the power steering of a BMW answered, from recorded answers (facts only) |
| [ELM327 data sheet](https://www.scantool.net/scantool/downloads/103/elm327dsh.pdf) | maker's document | How the adapter handles an address byte (facts only) |
| [meatpi-components](https://github.com/meatpiHQ/meatpi-components) | AGPL-3.0 | That an address left on sent standard questions to the wrong unit (facts only) |
| [abrp-obd](https://github.com/Iternio-Planning-AB/abrp-obd) | Apache-2.0 | That a locked BMW can sound its alarm when it is asked (facts only) |
| [Dauntless Devices](https://dauntlessdevices.com/obd-device-triggering-alarm-on-bmw-and-mini-cooper/) | vendor page | The same for BMW and MINI (facts only) |
| [WiCAN issue 616](https://github.com/meatpiHQ/wican-fw/issues/616) | user report | That two units of a MINI F56 answered (facts only) |
| [klavkarr](https://www.klavkarr.com/compatible/opel-corsad-43000123) | commercial page | The bus speed of the Corsa D (facts only) |
| [EntryNav2-CarPlay](https://github.com/oguzkarcan/EntryNav2-CarPlay) | GPL-3.0-or-later, parts PolyForm Noncommercial | The idea of CarPlay on this head unit, and what a unit needs for it, taken over as a description in our own words (facts only; no code, tables or text) |
| [Entrynav2 wired CarPlay port](https://github.com/zukica/Entrynav2-wired-carplay-no-wifi-port) | GPL-3.0 | Where the authentication chip of the head unit is expected, and its USB rule for Apple devices (facts only; no code or text) |
| [California BAR](https://www.bar.ca.gov/pdf/on-board-diagnostic-test-reference.pdf) | public agency | The cars where connecting a tool is risky |
| [btleplug](https://github.com/deviceplug/btleplug) | MIT, Apache-2.0, BSD-3-Clause | Bluetooth LE (dependency) |
| [serialport](https://github.com/serialport/serialport-rs) | MPL-2.0 | Serial ports (unmodified dependency) |
| [rmcp](https://github.com/modelcontextprotocol/rust-sdk) | Apache-2.0 | MCP server (dependency) |

An optional check decodes the sample readings of a PyPSADiag copy with every definition and prints counts only:

    ARGAMAK_PYPSADIAG_DIR=/path/to/PyPSADiag cargo test --test pypsadiag -- --nocapture

On Linux, btleplug links the system's libdbus (AFL-2.1 or GPL-2.0-or-later).
