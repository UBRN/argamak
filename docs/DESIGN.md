# Argamak design (0.0.x: reads cars, writes only to the simulator)

Argamak is a middle layer between a car and its clients (command line, MCP clients). One core knows how to talk to
cars; every client uses the same core. Brand knowledge lives in data files, not in code.

    client (CLI, MCP, web page) -> core (session, UDS, guard) -> transport (simulator, serial, Bluetooth) -> car
                             ^ profile (TOML per car family)

## Rules that do not change without a new design decision

1. Argamak cannot change a car. Requests that change something exist only as a separate type, and only the simulator
   implements the transport for that type. No flag, setting or argument can send one to a serial or Bluetooth transport.
   Opening that path is a new design decision by the owner, after reading has worked on the real car.
2. The guard is an allowlist and is the only path to the transport. Allowed services: 01, 02 for freeze frame 0, 03, 06,
   07, 09, 0A, 22, 10 01, 10 03, and 19 02 with one fixed status mask. None of them changes a setting. Everything else is
   refused before a byte is sent. Adapter (AT) commands come from a fixed enum; no client can pass a raw string to the
   adapter. 10 03, the special session, needs a person's yes for the one unit it is sent to, and is never sent to a safety
   module.
3. "No answer" is an error, never "no faults". Missing data is null with a reason, never zero. A list of fault codes, empty
   or not, is accepted only when two separate readings agree, when every control unit that is known to respond gave it
   complete and valid, and when nothing else that was heard speaks against it. A code that did not come in two readings is never dropped:
   it is shown as that, and the list is not known. The details are under
   "[When a list of fault codes counts](#when-a-list-of-fault-codes-counts)".
4. Every result says where it came from: `source` is `simulator` or `vehicle`. Simulated data is never unlabelled.
   A result about a file that a person brings, the head unit check, says `file`: nothing shows where it came from. Two
   backups of different sources are `mixed`.
5. Identity data is masked by default in every output: the whole VIN, serial numbers, and what else
   [SAFETY.md](SAFETY.md#what-is-hidden) lists. Only the CLI has `--show-identity`. MCP has no way to unmask. The exceptions
   are files that only their owner can read: the file of a full reading, which a person asks for by name and of which the
   screen shows no value, and the snapshots of a change.
6. Connecting to a real adapter is explicit: `--port /dev/cu.X` or `--ble NAME`. The default target is the simulator. There is
   no auto-connect to an adapter that was merely found.
7. One request at a time. What comes when nothing is due is not taken for an answer, and ends the connection. What it says
   is not thrown away either: a late list counts as evidence, and a late second answer takes a value back.
8. Supported: ISO 15765-4 CAN at 500 kbit/s, 11-bit identifiers, and for the modules of a profile that says so 29-bit
   identifiers or an address byte in front of every frame (CAN extended addressing, as BMW uses it). A car that speaks
   something else stays silent: that is an error, and it names the protocol as a possible cause.
9. When the state of the adapter or of a request is uncertain, nothing more is sent on that connection. The one exception is
   the reset at its very start, which is sent once more after the line has gone quiet: it gives a known state.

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
- `bmw-fg`: BMW F and G series. Standard OBD-II, and fault codes and identification of single units behind the
  identifier 6F1, told apart by an address byte; brakes, steering and airbag give codes only. A unit is listed when
  public recordings from two unrelated projects show it answering. Never tried on a car by this project; that a unit
  gives its codes through an ELM327 is assumed from the standard. Status: unverified.
- `mini-f`: MINI F55 to F60. Standard OBD-II only until a second independent source shows the answers of more than two
  units. Status: unverified.
- Nobody should ask a locked BMW or MINI: an armed alarm can go off, and Argamak cannot tell. Both profiles also name the
  head unit for `headunit` ([CARPLAY.md](CARPLAY.md)).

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
| Save the readable zones without identity data to a new file | `argamak backup <module> --out DIR` | not in MCP |
| Compare two backups offline | `argamak diff A B` | not in MCP |
| Check a head unit for CarPlay, offline, BMW and MINI only | `argamak headunit collect`, `headunit check FILE` | not in MCP |
| Identify a module | `argamak identify <module>` | `identify` |
| Plan one change | `argamak plan <module> <zone> <field> <value>` | `create_plan`, `show_plan` |
| Plan a restore | `argamak plan-restore <module> <zone> --from SNAPSHOT` | not in MCP |
| Undo, restore, recover, simulator only | `argamak undo`, `restore`, `recover` | never in MCP |
| Apply a plan, simulator only | `argamak apply PLAN` | never in MCP |
| Read everything into one private file | `argamak full-read --out FILE [--module NAME]` | not in MCP |
| Write a text about one car for a public test report | `argamak report --car .. --year .. --adapter .. [--module NAME]` | not in MCP |
| Start the MCP server on stdio | `argamak mcp` | |

`--record FILE` writes the conversation with the adapter into a new file, for the commands that only read a car, and never
over MCP. What is left out of it is decided before anything is written (`src/car/cover.rs`).

`--special-session UNIT` allows the special session of one unit for one command, and can be repeated. Over MCP it is the
argument `special_session` of a tool that reads a unit; left out, it is false. What it does is under "[The special
session](#the-special-session)".

`--json` prints the result as JSON, in the same structure as the MCP tool where there is one. `headunit collect` prints a
shell text and has no such form. The exit status is in the [README](../README.md#exit-status). A backup is never overwritten
and records source, profile, module, time and the raw hex of each zone; the VIN zone is left out and listed as omitted.

The MCP server takes its target from its start arguments. A client cannot switch it to a real port.

## Reading

- **Identify before decoding.** A module that exists in several variants (PSA multimedia: RCC, NAC, IVI) is identified
  first. Definitions are used only when the identification matches, or when the person names them, which is then stated in
  the result, with a warning when the unit calls itself something else. Otherwise nothing of its settings is read, and the
  result says why. A wrong definition file gives believable wrong values, so guessing is not allowed. Without definitions it
  is not known either which zones there are, and trying numbers on a car is not offered.
- **Definitions are strict.** A key the decoder does not know makes that field undecoded with a reason. Scale, offset and
  sign are applied or the field is refused.
- **A full reading** takes what the standard services list (01, 02, 06, 09), the fault codes, and the identification, serial
  number, codes and settings of the modules a person names, as far as the profile and the definitions know them. Only what a
  unit says it has is asked for, and as in all of standard OBD every unit hears the question. Service 09 is sent only after
  the car has answered on CAN. When no unit answers the first question, also not when it is asked again, the standard parts
  are left out and the named modules are still tried. A part that cannot be read keeps its reason and the rest goes on. A
  list of what there is to ask for is asked for once more when it came damaged or not at all; a value that left the
  connection uncertain is not. The rest of a part is left after five requests in a row without an answer, after three
  connections in a row that break, or after six in all; two failed tries to connect end all standard parts. There is no
  command that reads all modules.
- **The file of a full reading** is made before anything is opened, is never written over another one, and is brought up to
  date after every step, so a reading that is broken off keeps what it had. The lists and values in it are judged again each
  time: what comes later can take back what an earlier state of the file had. Bytes stay beside their meaning. `finished`
  says that the reading came to its end, not that every part is whole.

### When a list of fault codes counts

Lost characters, a late answer or two lines that ran together change a list, and an empty list looks like good news. So a
list counts only when all of this is true:

- **Two readings are the same:** the same codes, each equally often, in any order, and for a module with the same whole status byte.
- **Everybody gave it.** For the standard lists that is the engine unit and every unit that the command has heard from.
  A unit that only answered a request for it alone is not expected there.
- **Each of the two fits in itself:** length, count, sender and status bits. A code whose status has none of the bits asked
  for, and bits that the module says it does not support, makes the list incomplete. So does a module that names one code
  twice in one answer, with two states; both are shown, whatever a later answer says.
- **Nothing speaks against it.** Evidence against a list is a code that came, but not in two readings, or out of turn, and
  anything else the unit sent that cannot be read whole. Two equal readings do not outvote it. An error of the adapter or
  of the connection behind the last answer counts against all three standard lists, and against the list of a module when
  it comes while Argamak listens after it; one in the answer to the last setting is only said beside the list. There are
  two exceptions. Damage that can be this same list with one run of characters lost is
  no evidence. And a fault that two equal readings have in one state, and another reading in another state, is given in
  the state of the two.
- **The unit counts as many.** A full reading also asks for the warning light, and with it each unit says how many confirmed
  codes it has. When that is another number than its list of stored codes has, the list is not known, and the reason gives
  both numbers.

Otherwise the list is not known. Codes that two readings had are then shown as an incomplete list, and codes that came once
apart from them (`seen_once`), with the reason.

The name of a module code, such as B1234-11, follows the usual way of writing. A maker may use another; the three bytes
beside the name are what the module sent.

**How often it is read.** The three standard lists are read one after the other and then all again, so that a late answer to
one of them meets a question for another and is noticed. Between two readings Argamak listens for two seconds. A third
reading follows only when no two are the same and at least one gave a whole list. There is no fourth. The list of one module
is asked for a second time only after a reply, whole or damaged: silence, a refusal or an error of the bus is the result.
Only a refusal that a special session may lift is asked about once more in that session, when a person allowed it.
"Busy" is a reply that asks for another try. After a first whole list, a refusal is a reading that gave none, and a third
one may follow. For a safety module the limits are narrower, see
"[Safety modules](#safety-modules-read-never-write)".

**Damaged lines are read by their digits.** Spaces, line ends and bytes get lost on the way, so a line that is no clean
frame is not split at its spaces but read digit by digit. It is never taken for an answer. The codes that can be read before
the damage are shown as seen once. When it shows only that something was said, the list is not known.

### When a value counts

- **One reading is enough only when its frames prove that nothing was lost.** A frame of less than eight bytes that ends
  exactly where its message ends, and in a digit that filler has, proves nothing: it is whole, or it was filled and lost
  bytes. Such a value is asked for again until a reading proves itself or two in a row are the same. When the tries are used
  up before that, there is no value, and the reason says so. This can happen to a live value that changes each time.
- **A unit that offers the value and is missing from the reply** makes the values of the others doubtful: its line may have
  run together with the one before, and then a value stands under the wrong name. The question is asked again. If the unit
  stays missing, no value is given and the reason names it. The engine unit is the exception: the values of the others stand
  without it, and the result says that it is missing. When it is not known whether a silent unit offers the value, the
  question is asked again too, and the last answer of a live value is given. What a unit offered before a connection broke
  still counts after it.
- **A second answer takes a value back.** When a unit answers a question once more after that was over, nobody knows which
  answer is right. What hangs on it goes too: the values that need this scale, the values of a freeze frame when the code it
  was kept for is taken back, and the decoded settings when it was the identification. A full reading keeps the bytes of
  what hangs on it, without a meaning.
- **A vehicle number from service 09 is 17 of the letters and digits that such numbers have,** and all units give the same
  one. Of anything else the bytes are kept, and it is said that nobody knows whose car this is. The check digit is not looked at: only some countries use it.

### Limits of one question and of one command

- **One question has one limit.** Whatever the reasons to ask again are, its request is sent four times at most, and no
  answer is waited for longer than 30 seconds in all, also when it goes on over a new connection. Setting up the adapter and
  the pauses for listening come on top. A request to change the session does not count among the four, and is not repeated
  because its answer is unclear.
- **One command has one memory.** It holds which units were heard and which of them have an address byte, what was said
  out of turn, and what to know about the adapter, over all connections of the command. Every connection ends with a
  listening time of 1.1 seconds. `report` and `full-read` judge their lists and values by all that was heard until their
  end, so a code that comes while a module is read still counts. What comes after the end is lost, and the next command
  knows nothing of it.
- **Several connections** for one reading are used by `report` and `full-read` only. `dtc`, the web page and MCP have one
  for a reading: when a late answer ends it after the first round, no list is accepted, and what was seen is shown.
- **An adapter that does not know a setting.** Without `ATAT0` or `ATSTFF` it may miss a slow unit. It is used all the same,
  and a note says so: silence is an error and never "no codes". Without `ATCRA`, the receive filter, no module is asked.

### The special session

The extended diagnostic session of ISO 14229 (request 10 03) is not opened by itself. Some units give a part of their data
only there. What a unit refuses in its default session is "not read", with the reason and, where the session may help, the
option that allows it for this unit. With that option it is opened only after such a refusal, and left at the end of the
conversation. The option is an error before anything is sent when it names a safety module. Working on a change in the
simulator is the one exception: planning, applying, taking back and recovering may open the session of the unit that the
change is for.

A refusal of 10 03 is clear: the unit is still in its default session. After any other answer but a yes nobody knows which
session it is in. Then nothing more is sent on that connection, also no 10 01, and the result says that the session is not
known and that the unit leaves it by itself after about five seconds.

### What this cannot see

The counts below come from replies that were damaged on purpose, away from any car. They say how often such a loss does harm,
not how often it happens.

- **The same loss in every reading of a list of a module.** About 1 cut in 9,800 changes a digit of a state, so a code is
  shown as active or stored when it is not, or the other way round. In 19 of 4.6 million a code was hidden, with a note that
  codes were left out. None gave "no codes" without such a note.
- **A second unit whose line is lost in every reply.** Nobody knows then that it is there. In 1,119 of 7.3 million this gave a
  false "no codes".
- **A live value while one unit asks for time.** Its line can run together with the answer of another unit. In 265 of 386,520
  a wrong value was given.
- **An exact copy of the first list that comes late,** in the moment in which the unit asks for time in the second reading. It
  is taken for the second reading, and the two are then one.
- **A loss before the filler of a unit is known.** A filled frame that lost bytes is known as damaged once the unit was seen
  to fill this kind of frame with the same byte. Before that it looks like the whole short answer of another unit.

### Other ways to read

- **Bluetooth LE transport.** Explicit `--ble <name>`. Argamak writes only to a device whose name and services match a
  known OBD adapter profile. Scanning alone never connects. A command that has to connect again takes only the adapter it
  began with: another one of the same name may be in another car.
- **The web page** holds the core as WebAssembly and reads on the phone itself ([WEB.md](WEB.md)). It has questions for
  status, fault codes and live values, and none that shows identity data or changes anything; what plans and applies changes
  is not built into it. What it reads is sent nowhere.
- **Units behind an address byte** (BMW). The adapter puts the byte in front of every request (`ATCEA`). The unit puts the
  address of the tester, `F1`, in front of every frame of its answer, so a frame holds one byte less. Which units do that
  is known in one place (`src/car/frames.rs`). The byte is taken off as soon as a line is read, and every rule above
  counts for what is behind it, also for damaged and late lines. A whole frame without it is not the answer of the unit
  and ends the connection. The byte is switched off for a standard question in between and when the unit is left; when the
  adapter does not confirm that, nothing more is sent, and the result says so. Some copies of the adapter may accept the
  command without using it. The unit is then silent, which is an error that names this cause and never "no codes".
- **Volvo SPA modules** over 29-bit CAN: identification only, from a fixed list of data identifiers in the profile. Free
  reading of arbitrary identifiers is not offered there: a read has upset a driver-assistance module on a related car.

## Changing settings (simulator only)

    backup -> plan -> person applies in a terminal -> read back -> record

1. A **plan** changes exactly one field of one zone, or puts one whole zone back as it is in a snapshot. It stores the
   module identification, the raw old bytes, the raw new bytes, the backup it rests on, and an expiry. Same length is
   required.
2. For one field the planner decodes, encodes and compares: any bit outside the chosen field that would change refuses the
   plan. The unchanged value must encode back to the exact original bytes, or the zone is not writable.
3. Only zones for which the profile has a setting can be planned. These settings are meant to be generous with hidden
   comfort, display, sound, lighting-mood, locking, window, mirror, menu and phone-mirroring features. Airbag, belts,
   brakes, stability, steering, driver assistance, immobiliser, keys, mileage, emissions, vehicle identity, equipment
   presence and firmware are never among them, and a test checks them against a second, separate deny list.
4. **Apply** is a command of the terminal program only: it needs an interactive terminal and a typed phrase that contains the
   zone and the new value. MCP can create and show plans; it has no apply. This is a barrier, not a proof: an agent with a
   shell could imitate a person, which is one reason rule 1 exists.
5. Before writing: re-read; if identification or old bytes differ from the plan, stop. Write once, never repeat blindly
   after a timeout, read back, compare bytes. The first problem stops everything and says what is known and unknown.
6. A restore is a plan built from a snapshot of the same unit; a snapshot of another module or unit is refused. The file
   that `backup` writes is for comparing only: it leaves the serial number out, so nobody can tell which unit it is from.
7. Every attempt is appended to a local log without identity data. When that fails, a note says so.

Security access for coding uses the published PSA seed/key function with the unit's coding key. There is one attempt; a
refusal ends the operation. There is no key search and no reading of PINs or keys from a car.

## Snapshots and recovery

Recovery is designed before writing. A change that cannot be undone is not started.

1. **Automatic snapshot.** Apply first saves every readable zone of the module: raw bytes, module identification, Argamak
   version, time. It is read twice; if the two readings differ, nothing is written. Only a zone that the profile lists as
   changing by itself, such as a counter, may have another value of the same length. A snapshot that is incomplete for the zone
   being changed, or that cannot be saved and read back from disk, stops the operation. Errors here are never swallowed.
2. **Protected copies.** Snapshots are write-once files with a checksum, kept in two directories, never overwritten or deleted
   by Argamak. The first snapshot of a module is marked `original`. A damaged file is reported and not used.
3. **Journal before the write.** The intended change is recorded on disk, then sent, then marked verified. After a crash, an
   unplugged adapter or a dead battery, the next start finds the open entry and refuses new changes until `argamak recover`
   has compared the module with the journal and said which of old value, new value or unknown it holds.
4. **Undo.** `argamak undo` turns the last verified change into a plan back to the old bytes. `argamak restore` lists the
   snapshots, originals first; `argamak restore SNAPSHOT` shows every difference, says which zones it cannot put back, and
   creates one plan for each of the others. Both pass the same checks and the same human approval as any change, on the same
   unit only.
5. **Preconditions.** Before a write: supply voltage inside a safe range and stable, vehicle speed zero and engine off as the
   car reports them, one client only, no other open journal entry. A value that cannot be read counts as not met.
6. **After the write.** Read back and compare the changed zone and all other zones with the snapshot. Any unexpected
   difference is shown at once with the snapshot that shows the way back. Argamak does not send further writes on its own to
   repair a surprise.
7. **Fault codes after a change.** The list of the unit is read before and after it, by the
   [rules for every list](#when-a-list-of-fault-codes-counts), and what comes while the unit is closed counts too.
   - *New* is a code that is certain now and that the certain list from before the change did not have. Another state of a
     known fault is not new.
   - *May be new* is a code that came only once, or any code when there is no certain list from before the change.
   - *Not known* is said with the reason when one of the two lists is not certain, also beside codes that are new. Then
     there is no "no new fault codes", and the exit status is 3, although the change itself is verified. The one
     exception: a certain empty list afterwards has no new code, whatever was there before.

   A restore of several zones stops after a new code, and also when the codes are not known.
8. **"Verified" means read back at once.** It does not show that the unit keeps the value when the ignition has been off
   and on again.
9. **Honest limit.** A snapshot restores settings. It cannot repair a unit that no longer answers. The program and the
   README say so before the first change.

The rules above have tests that inject the failure: lost connection at each step, wrong read-back, changed neighbour
zone, full disk, damaged snapshot, low voltage, killed process.

## Shape for readers and contributors

The project is meant to become a shared, tested body of knowledge about cars. Someone who knows a car but not Rust must be able
to contribute, and someone who knows Rust must find their way in an hour.

- **Layers point one way:** `app` (command line, MCP, web page) -> `change` (plan, apply, undo) and `read` (faults, live
  values, zones) -> `car` (requests, replies, sessions, guard) -> `link` (serial, Bluetooth LE, web page, simulator).
  `store` (snapshots, journal) and `knowledge` (profiles, definitions) are used from above and know nothing about links. No
  layer reaches upward.
- **Knowledge is data.** `knowledge/<brand>/<family>.toml` holds modules, addresses, settings and features. Every entry has
  a source link, a licence-safe origin, an evidence level (`documented`, `reported`, `confirmed`) and, when confirmed, the
  car, year, adapter and date. A test rejects an entry without these. Adding a car needs no code.
- **Test reports are first-class.** `argamak report` writes a short text a person can paste into an issue: car, year,
  adapter, what answered and what did not. No fault code, live value or identity data goes into it, and nothing is posted by
  the program. Confirmed entries point to such reports.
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

Brakes, stability, steering, airbag and driver assistance can be read: fault codes of the modules a person names, on request
(`argamak dtc --module abs`, also with `report` and `full-read`; service 19 02), and nothing else. They cannot be planned or
written. A wrong value there can hurt people in and around the car, and correct work needs calibration this tool cannot do.
There is no scan over all modules: on related cars a scan that reached the brake module has raised warnings.

Reading alone has upset such a module in rare cases. So its list is asked for twice at most in a command, never a third
time, also over a new connection. The second request follows only when the first brought a whole list, or a damaged one that
clearly begins as a list and has nothing else beside it. It never follows a refusal, "busy", silence, or a "please wait"
without a whole list behind it, also when that came damaged. When the two readings differ, every code of both is shown,
those that only one had as seen once, and the list is not known. No special session is ever opened, and no option allows it.
The person is told so before the adapter is opened, and an MCP client in the description of `read_faults`.

The three standard lists are a question to the whole car. A safety module that answers it is asked as often as the lists
are read, so each of them up to three times.

## Sources and licences

Argamak is released under the MIT licence.

No GPL, AGPL, non-commercial or unlicensed code or data enters this repository. Ported permissive code keeps its notice in
`THIRD_PARTY.md`, and README lists every project that ideas, facts or code came from. Zone definitions stay outside.

## Later, each its own decision

Writing to a real car, DoIP, a full-screen terminal interface, other brands, single control units of a MINI, CarPlay
beyond the check of a head unit, publishing the web page, the app around it on an iPhone, and whether anything is
ever counted about its use.
