Argamak: a swift steppe horse. Your car's horses, readable by your agent.

A read-only layer between a car and the things that want to read it: a command line and an MCP server, in Rust.
One core talks to the car through an ELM327-style adapter. Brand knowledge lives in data files.

## Status

**Version 0.0.1, experimental. Simulator only so far: Argamak has never been tried on a real car or a real
adapter.** Module addresses, identification rules and zone definitions for real cars come from public projects and
are unverified here. Treat the first run on a car as a test of Argamak, not of the car. The full contract is in
[docs/DESIGN.md](docs/DESIGN.md).

Supported: ISO 15765-4 CAN at 500 kbit/s, with 11-bit identifiers, and with 29-bit identifiers for the modules a
profile lists. A car that does not answer gets an error that says the protocol is not supported or the ignition is
off.

## Build

    cargo build --release        # target/release/argamak
    cargo test

Built and tested on macOS (arm64). Linux is untried (the Bluetooth part needs the D-Bus development files there);
Windows is not supported.

## Command line

Without `--port` or `--ble` everything runs against the built-in simulator, and every result says
`source: simulator`.

    argamak profiles                       # car families, their modules and status
    argamak ports                          # list serial ports; opens nothing
    argamak status                         # adapter, voltage, does the car answer
    argamak dtc                            # stored, pending and permanent fault codes (standard OBD-II)
    argamak live rpm coolant_temp --samples 5
    argamak live                           # all known values

Manufacturer modules need a profile. Zones also need definitions (see below); with the simulator, the invented
definitions in this repository work:

    export ARGAMAK_ZONES_DIR=tests/fixtures/zones
    argamak --profile psa-aee2010 identify ivi
    argamak --profile psa-aee2010 dtc --module abs
    argamak --profile psa-aee2010 zones bsi
    argamak --profile psa-aee2010 zones ivi --zone A001
    argamak --profile psa-aee2010 zones bsi --zone F190 --show-identity
    argamak --profile psa-aee2010 backup bsi --out .
    argamak diff first.json second.json
    argamak --profile volvo-spa identify cem

On a real adapter, name the serial port or the Bluetooth LE adapter. Nothing connects on its own.

    argamak --port /dev/cu.X --profile psa-aee2010 status
    argamak ports --scan                   # also lists Bluetooth LE adapters in range; connects to none
    argamak --ble IOS-Vlink --profile psa-aee2010 status

Add `--json` to any command for the same structure the MCP tools return. Errors are then JSON with `source` and
`error`.

`dtc` says "no codes" only when every control unit that answered the first request gave a complete, empty list.
Otherwise the list is an error, or `INCOMPLETE` with the codes that were read and the units that are missing. When
several units answer a live value, the engine unit (7E8) is used and named.

`dtc --module NAME` reads one module (service 19 02 with status mask 09) and shows for each code whether it is
`active now` and whether it is `stored`. Codes that are only pending are not listed. There is no scan over all
modules. Codes are shown as they are, without texts.

A result is also incomplete when a module could not be confirmed back in its default session.

Exit status: 0 everything asked for was read, 3 some of it could not be read or determined (the output says which),
1 the command failed, 2 the arguments were wrong. The simulator has one zone that refuses and one that never answers,
so `zones bsi` ends with 3 by design.

## Bluetooth LE

`--ble NAME` takes the exact name the adapter advertises. Argamak looks only for names that OBD adapters use, needs
exactly one device with that name, and writes only when the device offers the characteristics of a known adapter
profile (FFF0, 18F0, FFE0, FEE0, E781 or the Nordic UART service). A second app that is connected to the adapter
hides it. Every command, and every MCP call, scans and connects anew, which takes several seconds.

On macOS the program that starts Argamak needs the Bluetooth permission: System Settings, Privacy & Security,
Bluetooth, then add the terminal (or the application that starts the MCP server). Without it the command fails or
times out. Which application macOS asks for when an MCP client starts Argamak has not been tried.

## MCP

The target is chosen when the server starts and a client cannot change it. Start it against the simulator:

    claude mcp add argamak -- /path/to/argamak mcp
    codex mcp add argamak -- /path/to/argamak mcp

Or with a profile, definitions and, deliberately, a real adapter:

    claude mcp add argamak -- /path/to/argamak mcp --profile psa-aee2010 \
        --zones-dir /path/to/PyPSADiag --port /dev/cu.X

Tools: `list_profiles`, `list_ports` (serial only; no tool scans for Bluetooth), `status`, `read_faults` (with an
optional `module`), `read_live`, `read_zones`, `identify`. `read_zones` without a zone reads every zone of the module,
which can take minutes on a car and returns a long answer; a client may give up waiting. Ask for one zone when you
can. Only one call talks to the car at a time; a second one is answered "busy". A cancelled call sends nothing more.

## Safety limits

- Argamak cannot change a car. It has no write, clear, reset, routine, security access or programming request.
- One allowlist sits in front of the adapter: OBD services 01, 03, 07, 0A, UDS 22, the one request 19 02 09, and the
  default and extended sessions. Anything else cannot be built. Adapter commands come from a fixed list.
- Brakes, airbag and steering give fault codes only. The `volvo-spa` modules give identification only, from the list
  in the profile: there is no free read of identifiers there, because such a read has upset a driver assistance
  module on a related car.
- When the state of the adapter or of a request is uncertain (a timeout, an adapter reset, a failed write, an
  unanswered "response pending"), nothing more is sent and the rest is reported as not read.
- Reading is not the same as doing nothing. It puts requests on the car's diagnostic bus and may open an extended
  diagnostic session. Do it with the car parked.
- A value that could not be read is shown as an error or `null`, never as zero or "no faults".
- VIN and other identity data are hidden unless you ask on the command line with `--show-identity`; backups never
  contain them. This rests on the identification identifiers F180 to F19F and a few others (F114, EDA0, ED20, F13F,
  0004), names in the definitions and the look of the data, so it can miss something. Read a backup or an output
  before you share it.
- Run one Argamak against an adapter at a time.

## Profiles

| Profile | Cars | Modules |
|---|---|---|
| `generic-obd` | any car with standard OBD-II | none |
| `psa-aee2010` | Opel Corsa F and relatives | `bsi`, `ivi` (zones, identification, codes); `abs`, `airbag`, `steering` (codes) |
| `volvo-spa` | Volvo XC60 2018 and relatives | `cem`, `ecm`, `tcm` (identification) |

They are in `profiles/`, with the source of every address, and are built into the program. All are `unverified`.

PSA body and multimedia diagnostics are on OBD pins 3/8. An adapter that listens on pins 6/14 needs a bridge cable
to reach them. Public sources disagree about brakes and steering: try them without the cable too. Standard OBD-II is
on pins 6/14 and may not answer through such a cable. Do not use that cable on the Volvo.

The adapter must accept the settings for long replies (`ATFCSH`, `ATFCSD`, `ATFCSM`) and, for the Volvo modules,
`ATSP7` and `ATCP`. An adapter that refuses one gets an error that names it. This has not been tried on any adapter.

## Zone definitions

Zone definitions are read at run time from a checkout of
[PyPSADiag](https://github.com/Barracuda09/PyPSADiag), given with `--zones-dir` or `ARGAMAK_ZONES_DIR` (the root of
the checkout, so that included files are found). Those files are licensed under GPL-2.0 by their authors. They are
not part of this repository and none of their content is copied into it; the files under `tests/fixtures/zones` are
invented for the simulator.

**Multimedia units.** The unit at 764 can be an RCC, a NAC or an IVI, and the wrong definitions give believable wrong
values. Argamak reads identifier F080 first and uses definitions only when the supplier (bytes 6 to 7) and the
software variant (bytes 19 to 22) both match a kind in the profile. Otherwise nothing is decoded; `identify ivi` shows
the raw bytes, and you can name the definitions yourself with `--definitions RCC`, `NAC` or `IVI`. The result then
says that a person chose them. The RCC rule was also seen in one published reading; the NAC and IVI rules rest on one
public database.

**Decoding.** Switches, choices, numbers (shifted, scaled, signed, mileage), byte ranges (hex, text, date), shared
choice lists and included zones are read as the original application reads them. Where that would guess, Argamak
shows raw bytes with a reason instead:

- a key the decoder does not know, or a definition written for a zone of another length;
- a switch whose mask does not say which level is "on";
- a choice list that matches one value with several names, or that seems numbered from the field's lowest bit
  (only the value 0 is shown then);
- a date that reads differently as numbers and as decimal digits;
- supplier and tool codes, which are shown as codes, not as names.

An optional check decodes the sample readings of a checkout with every definition and prints counts only:

    ARGAMAK_PYPSADIAG_DIR=/path/to/PyPSADiag cargo test --test pypsadiag -- --nocapture

## Backups

A backup records the program version, the module's identification (when it could be read), which definitions listed
the zones and who chose them, the raw bytes of every zone, and every zone that was left out or could not be read,
with the reason.

## Licence

MIT, see [LICENSE](LICENSE). Ported code keeps its notice in [THIRD_PARTY.md](THIRD_PARTY.md).

## Sources

| Project | Licence | What came from it |
|---|---|---|
| [PyPSADiag](https://github.com/Barracuda09/PyPSADiag) | GPL-2.0 | The definition format and how values are read (no code); addresses of the body computer, multimedia and steering units. Its files are read at run time and used by the optional check; none are copied |
| [PSA-RE](https://github.com/prototux/PSA-RE) | Apache-2.0 | How F080 tells RCC, NAC and IVI apart; addresses of brakes, airbag and steering |
| [arduino-psa-diag](https://github.com/ludwig-v/arduino-psa-diag) | GPL-3.0 | Addresses of brakes and airbag (facts only) |
| [Caruspex](https://github.com/SenseiIssei/Caruspex) | MIT | Ported: Bluetooth adapter profiles and the adapter name rule. Also the 29-bit address formula |
| [OBDb Volvo-XC60](https://github.com/OBDb/Volvo-XC60) | CC BY-SA 4.0 | Volvo module addresses seen in recorded answers, and the address formula (facts only) |
| [obd2tool](https://github.com/kyle799/obd2tool) | MIT | The 29-bit address formula |
| [polestar-diag](https://github.com/martti/polestar-diag) | MPL-2.0 | Volvo module numbers, identification identifiers, identifiers that hold identity data (facts only) |
| [polestar4-doip](https://github.com/kylegordon/polestar4-doip) | MIT | Identification identifiers, identifiers that hold identity data, the warning about reads that upset a module |
| [SPA-Tools](https://github.com/Rtolber345/SPA-Tools) | none stated | Volvo module numbers (facts only) |
| [btleplug](https://github.com/deviceplug/btleplug) | MIT, Apache-2.0, BSD-3-Clause | Bluetooth LE (dependency) |
| [serialport](https://github.com/serialport/serialport-rs) | MPL-2.0 | Serial ports (unmodified dependency) |
| [rmcp](https://github.com/modelcontextprotocol/rust-sdk) | Apache-2.0 | MCP server (dependency) |

On Linux, btleplug links the system's libdbus (AFL-2.1 or GPL-2.0-or-later).
