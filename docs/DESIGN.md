# Argamak design (0.0.x: reads cars, writes only to the simulator)

Argamak is a middle layer between a car and its clients (command line, MCP clients). One core knows how to talk to
cars; every client uses the same core. Brand knowledge lives in data files, not in code.

    client (CLI, MCP, web page) -> core (session, UDS, guard) -> transport (simulator, serial, Bluetooth) -> car
                             ^ profile (TOML per car family)

## Rules that do not change without a new design decision

1. Argamak cannot change a car. Requests that change something exist only as a separate type, and only the simulator
   implements the transport for that type. No flag, setting or argument can send one to a serial or Bluetooth transport.
   Opening that path is a new design decision by the owner, after reading has worked on the real car.
2. The guard is an allowlist and is the only path to the transport. Allowed services: 01, 02 for freeze frame 0, 03, 06, 07,
   09, 0A, 22, 10 01, 10 03, and 19 02 with one fixed status mask. All of them only read. Everything else is refused
   before a byte is sent. Adapter (AT) commands come from a fixed enum; no client can pass a raw string to the adapter.
3. "No answer" is an error, never "no faults". Missing data is null with a reason, never zero. "No codes" is reported only
   when every control unit that is known to respond gave a complete, valid, empty list.
4. Every result says where it came from: `source` is `simulator` or `vehicle`. Simulated data is never unlabelled.
   A result about a file that a person brings, the head unit check, says `file`: nothing shows where it came from.
5. Identity data (VIN and any field a profile marks `identity = true`) is masked by default in every output. Only the
   CLI has `--show-identity`. MCP has no way to unmask. The one exception is the file of a full reading: a person asks
   for it by name, only they can read it, and the screen shows nothing of what is in it.
6. Connecting to a real port is explicit: `--port /dev/cu.X`. The default target is the simulator. There is no auto-connect
   to a port that was merely found.
7. One request at a time. After a timeout the late answer is discarded, not matched to the next request.

8. Supported: ISO 15765-4 CAN at 500 kbit/s, 11-bit identifiers, and 29-bit identifiers for modules of a profile that
   lists them. Other protocols are refused with a clear error.
9. When the state of the adapter or of a request is uncertain, nothing more is sent on that connection.

## Profiles

`knowledge/<brand>/<family>.toml`: id, display name, transport notes, status (`simulated`, `unverified`, `verified`), and modules
(name, tx id, rx id, optional pins, optional external zone file, source URL for each address). Do not invent addresses:
a module without a public source is left out.

- `generic-obd`: standard OBD-II only, any car.
- `psa-aee2010`: Opel Corsa F and relatives. Body computer 752/652 (two kinds, told apart by
  identification, both with `BSI2010.json`), multimedia 764/664 (RCC, NAC or IVI, chosen
  by identification). Diagnostic line on OBD pins 3/8; an adapter listening on 6/14 needs a bridge cable. Status: unverified.
- `volvo-spa`: Volvo XC60 2018 and relatives. Standard OBD-II, and identification of listed modules over 29-bit CAN.
  Status: unverified.
- `audi-mqb`, `audi-b8`, `audi-c7`: Audi A3 (8V) and Q2; A4 (B8), A5 and Q5 (8R); A6 and A7 (C7). Fault codes and, for
  some units, identification, over plain 11-bit CAN. Whether most units answer a request for their codes is assumed
  from the standard. Status: unverified.
- `opel-corsa-d`: standard OBD-II only; no module address has a public source that may be used.
- `bmw-fg`, `mini-f`: standard OBD-II only, since single units need an addressing with an extra address byte that
  Argamak does not have. A locked car is not asked: an armed alarm can go off. These two also name the head unit for
  `headunit` ([CARPLAY.md](CARPLAY.md)). Status: unverified.

Zone definitions are read at run time from a PyPSADiag checkout given by `--zones-dir` or `ARGAMAK_ZONES_DIR`. Those files
are GPL-2.0 and are not copied into this repository; tests use small hand-written fixtures in the same format.

## Core operations

| Operation | CLI | MCP tool |
|---|---|---|
| Profiles and their status | `argamak profiles` | `list_profiles` |
| Serial ports (list only) | `argamak ports` | `list_ports` |
| Connection, adapter, voltage, source | `argamak status` | `status` |
| Stored, pending, permanent codes | `argamak dtc` | `read_faults` |
| Live values with min, max, mean, count | `argamak live rpm coolant_temp --samples 5` | `read_live` |
| Decode zones of one module | `argamak zones <module> [--zone ID]` | `read_zones` |
| Save all readable zones to a new file | `argamak backup <module> --out DIR` | not in MCP |
| Compare two backups offline | `argamak diff A B` | not in MCP |
| Check a head unit for CarPlay, offline, BMW and MINI only | `argamak headunit collect`, `headunit check FILE` | not in MCP |
| Identify a module | `argamak identify <module>` | `identify` |
| Plan one change | `argamak plan <module> <zone> <field> <value>` | `create_plan`, `show_plan` |
| Plan a restore | `argamak plan-restore <module> <zone> --from SNAPSHOT` | not in MCP |
| Undo, restore, recover, simulator only | `argamak undo`, `restore`, `recover` | never in MCP |
| Apply a plan, simulator only | `argamak apply PLAN` | never in MCP |
| Read everything into one private file | `argamak full-read --out FILE [--module NAME]` | not in MCP |
| Start the MCP server on stdio | `argamak mcp` | |

`--record FILE` writes the conversation with the adapter into a new file, for commands that read a car and never over MCP.
Identity data and the content of settings are left out before anything is written (`src/car/cover.rs`).

`--json` on every CLI command prints the same structure the MCP tool returns. A backup is never overwritten and records
source, profile, module, time and the raw hex of each zone; the VIN zone is left out and listed as omitted.

The MCP server takes its target from its start arguments. A client cannot switch it to a real port.

## Reading

- **Identify before decoding.** A module that exists in several variants (PSA multimedia: RCC, NAC, IVI) is identified
  first. Definitions are used only when the identification matches, or when the person names them, which is then stated in
  the result. Otherwise nothing of its settings is read, and the result says why. A wrong definition file gives believable wrong
  values, so guessing is not allowed. Without definitions it is not known either which zones there are, and trying
  numbers on a car is not offered.
- **Definitions are strict.** A key the decoder does not know makes that field undecoded with a reason. Scale, offset and
  sign are applied or the field is refused.
- **A full reading** takes what the standard services list (01, 02, 06, 09), the fault codes, and the identification, serial
  number, codes and settings of the modules a person names. Only what a unit says it has is asked for, and as in
  all of standard OBD every unit hears the question. Service 09 is sent only after the car has answered on CAN. A part
  that cannot be read keeps its reason and the rest goes on. A list, or an answer that came damaged, is asked for once
  more; a value that left the connection uncertain is not. After three connections in a row that break, or six in all, the
  rest of that part is left. The file is made before anything is opened, is never written over another one, and is brought up to date after
  every step, so a reading that is broken off keeps what it had. Bytes stay beside their meaning. There is no command
  that reads all modules.
- **Bluetooth LE transport.** Explicit `--ble <name>`. Argamak writes only to a device whose name and services match a
  known OBD adapter profile. Scanning alone never connects.
- **The web page** holds the core as WebAssembly and reads on the phone itself ([WEB.md](WEB.md)). It has questions for
  status, fault codes and live values, and none that shows identity data or changes anything; what plans and applies changes
  is not built into it. What it reads is sent nowhere.
- **Volvo SPA modules** over 29-bit CAN: identification only, from a fixed list of data identifiers in the profile. Free
  reading of arbitrary identifiers is not offered there: a read has upset a driver-assistance module on a related car.

## Changing settings (simulator only)

    backup -> plan -> person applies in a terminal -> read back -> record

1. A **plan** changes exactly one field of one zone. It stores the module identification, the raw old bytes, the raw new
   bytes, the backup it rests on, and an expiry. Same length is required.
2. The planner decodes, encodes and compares: any bit outside the chosen field that would change refuses the plan. The
   unchanged value must encode back to the exact original bytes, or the zone is not writable.
3. Only zones on the profile's `writable` list can be planned. The list is meant to be generous with hidden comfort, display,
   sound, lighting-mood, locking, window, mirror, menu and phone-mirroring features. Airbag, belts,
   brakes, stability, steering, driver assistance, immobiliser, keys, mileage, emissions, vehicle identity, equipment
   presence and firmware are never on it, and a test checks the list against a second, separate deny list.
4. **Apply** is a command of the terminal program only: it needs an interactive terminal and a typed phrase that contains the
   zone and the new value. MCP can create and show plans; it has no apply. This is a barrier, not a proof: an agent with a
   shell could imitate a person, which is one reason rule 1 exists.
5. Before writing: re-read; if identification or old bytes differ from the plan, stop. Write once, never repeat blindly
   after a timeout, read back, compare bytes. The first problem stops everything and says what is known and unknown.
6. A restore is a plan built from a snapshot of the same unit; a snapshot of another module or unit is refused. The file
   that `backup` writes is for comparing only: it leaves the serial number out, so nobody can tell which unit it is from.
7. Every attempt is appended to a local log without identity data.

Security access for coding uses the published PSA seed/key function with the unit's coding key. There is one attempt; a
refusal ends the operation. There is no key search and no reading of PINs or keys from a car.

## Snapshots and recovery

Recovery is designed before writing. A change that cannot be undone is not started.

1. **Automatic snapshot.** Apply first saves every readable zone of the module: raw bytes, module identification, Argamak
   version, time. It is read twice; if the two readings differ, nothing is written. A snapshot that is incomplete for the zone
   being changed, or that cannot be saved and read back from disk, stops the operation. Errors here are never swallowed.
2. **Protected copies.** Snapshots are write-once files with a checksum, kept in two directories, never overwritten or deleted
   by Argamak. The first snapshot of a module is marked `original`. A damaged file is reported and not used.
3. **Journal before the write.** The intended change is recorded on disk, then sent, then marked verified. After a crash, an
   unplugged adapter or a dead battery, the next start finds the open entry and refuses new changes until `argamak recover`
   has compared the module with the journal and said which of old value, new value or unknown it holds.
4. **Undo.** `argamak undo` turns the last verified change into a plan back to the old bytes. `argamak restore SNAPSHOT` shows
   every difference and creates one plan per zone, original first. Both pass the same checks and the same human approval as
   any change, on the same unit only.
5. **Preconditions.** Before a write: supply voltage inside a safe range and stable, vehicle speed zero and engine off when the
   car reports them, one client only, no other open journal entry. A value that cannot be read counts as not met.
6. **After the write.** Read back and compare the changed zone and all other zones with the snapshot. Any unexpected
   difference is shown at once with the undo command. Argamak does not send further writes on its own to repair a surprise.
7. **Honest limit.** A snapshot restores settings. It cannot repair a unit that no longer answers. The program and the README say so
   before the first change.

Every rule above has a test that injects the failure: lost connection at each step, wrong read-back, changed neighbour
zone, full disk, damaged snapshot, low voltage, killed process.

## Shape for readers and contributors

The project is meant to become a shared, tested body of knowledge about cars. Someone who knows a car but not Rust must be able
to contribute, and someone who knows Rust must find their way in an hour.

- **Layers point one way:** `app` (command line, MCP, web page) -> `change` (plan, apply, undo) and `read` (faults, live values, zones)
  -> `car` (requests, replies, sessions, guard) -> `link` (serial, Bluetooth LE, web page, simulator). `store` (snapshots, journal) and
  `knowledge` (profiles, definitions) are used from above and know nothing about links. No layer reaches upward.
- **Knowledge is data.** `knowledge/<brand>/<family>.toml` holds modules, addresses, settings and features. Every entry has a source
  link, a licence-safe origin, an evidence level (`documented`, `reported`, `confirmed`) and, when confirmed, the car, year,
  adapter and date. A test rejects an entry without these. Adding a car needs no code.
- **Test reports are first-class.** `argamak report` writes a short text a person can paste into an issue: car, year, adapter, what
  answered and what did not, with identity removed. Confirmed entries point to such reports.
- **Readable code.** A file has one subject and a short opening comment that says why it exists. Names say what a thing is in a
  car, not only in a protocol. Comments explain reasons. No file grows past what a person reads in one sitting, about 400 lines
  without tests. Public functions return errors a person can act on.
- **No crash, no lost reason.** Whatever comes from an adapter, a car or a file ends in a result or in an error that says why
  and what to do. `src/lib.rs` forbids the ways a program can break, and `tests/damage.rs` feeds it damaged replies and
  files. If it breaks all the same, nothing more is sent, and an open change is found by `argamak recover`.
- **Growth without edits in the middle.** A new link, brand or client is a new file plus one registration line. If a change needs
  edits in more than two layers, the boundary is wrong and is fixed first.

## Versions

0.0.x: never tried on a car, or only by its authors. 0.1.0: reading confirmed on at least one real car with a published test
report. 1.0.0 only when reading, snapshots and recovery have proven stable on several cars.

## Safety modules: read, never write

Brakes, stability, steering, airbag and driver assistance can be read: fault codes of one named module at a time, on request
(`argamak dtc --module abs`, service 19 02), and their settings where definitions exist. They cannot be planned or
written. A wrong value there can hurt people in and around the car, and correct work needs calibration this tool cannot do.
A refusal is reported as it is: no extended session is
opened on these modules. There is no scan over all modules: on related cars a scan that reached the brake module has raised warnings.

## Sources and licences

Argamak is released under the MIT licence.

No GPL, AGPL, non-commercial or unlicensed code or data enters this repository. Ported permissive code keeps its notice in
`THIRD_PARTY.md`, and README lists every project that ideas, facts or code came from. Zone definitions stay outside.

## Later, each its own decision

Writing to a real car, DoIP, a full-screen terminal interface, other brands, single control units of a BMW or MINI,
CarPlay beyond the check of a head unit, publishing the web page, the app around it on an iPhone, and whether anything is
ever counted about its use.
