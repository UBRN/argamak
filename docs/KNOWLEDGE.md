# Adding what you know about a car

Brand knowledge is data, not code: text files that someone who knows a car can read and write. You do not need Rust.
If editing a file is not your thing, open a "car knowledge" issue with the same information.

## Where it lives

Each car family is one file, `knowledge/<brand>/<family>.toml`. Every file there is built into the program by itself:
adding a car needs no code.

`knowledge/never-changed.toml` lists the zones that must stay as they are. It is a file of its own on purpose, so that
a mistake in a car's file is caught by something that was written apart from it. A module with settings needs at least
one line there; see [What is never changed](#what-is-never-changed).

## What every entry needs

A module, a kind of module, a setting and a line of the never-changed list are all entries. A file with an entry that
lacks one of these three does not load, and a test says which one is missing.

**`sources`, one or more links.** Where can someone else check this? An `https` link to a public page or file. For
something you saw on your own car, open a "car test report" issue and use its link. Without a source, leave the entry
out. Never fill in an address that you guessed or worked out by analogy.

**`origin`, what allows it to be here.** One of these words; a licence that is not listed cannot be written down:

| Origin | Means |
|---|---|
| `own observation` | you saw it on a car yourself |
| `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause` | the source has this licence |
| `fact` | the source has another licence or none. You took one single fact, such as an address or a zone number, and say it in your own words. Nothing is copied |

Do not copy tables or files from GPL, AGPL, Creative Commons or unlicensed projects, also not as `fact`. The licence
rule is in [CONTRIBUTING.md](../CONTRIBUTING.md); the maintainer decides about every `fact`.

**`evidence`, how sure it is.**

| Evidence | Means |
|---|---|
| `documented` | a public source says it |
| `reported` | a person says it worked, or went wrong, on a car, or a public recording shows a real car answering |
| `confirmed` | seen on a car, with a test report |

A `confirmed` entry also says where it was seen: `car`, `year`, `adapter`, `date` and the link of the `report`, as in
the example below.

**No personal data.** No VIN, licence plate, serial number, name or location, also not in comments, example values or
the pages you link to on your own.

## The fields

The file:

| Field | Needed | Meaning |
|---|---|---|
| `id` | yes | brand and family, as in the path: `psa-aee2010` for `psa/aee2010.toml`. Used with `--profile` |
| `name` | yes | the cars, as an owner would say it |
| `status` | yes | `unverified` for anything new; `verified` only after reports from real cars |
| `notes` | yes | what a user should know |
| `serial_note` | no | wiring advice, shown with results from a real car |
| `obd_note` | no | what to say when the car does not answer standard OBD |
| `carplay_unit` | no | **BMW and MINI only:** the name a diagnostic tool shows for the head unit that `headunit check` looks at ([CARPLAY.md](CARPLAY.md)). A test rejects it in any other brand's folder |

One `[[modules]]` block for each control unit, with `sources`, `origin` and `evidence`:

| Field | Needed | Meaning |
|---|---|---|
| `name` | yes | short name, used in commands |
| `label` | yes | what it is in the car |
| `tx`, `rx` | yes | the CAN identifier it is asked on, and the one it answers on. Three hex digits (11-bit, up to 7FF) or eight (29-bit), both the same kind |
| `address` | no | **as on a BMW:** the unit's own diagnostic address, two hex digits, such as `"12"` for the engine unit. See [One identifier for many units](#one-identifier-for-many-units) |
| `pins` | no | OBD connector pins, such as `"6/14"` |
| `identify` | no | identification identifiers to read, only from F080 to F1FF |
| `identity` | no | zones whose content must stay hidden, such as F190 (the VIN) and F18C (the serial number). Both are needed when the settings of the module can be read |
| `codes` | no | `true` if its fault codes may be read |
| `safety` | yes | `true` for brakes, stability, steering, airbag and driver assistance, otherwise `false`. A test looks at the name and the label, but it cannot know every name: when in doubt, say `true`. Its list of codes is then read twice at most, and no special session is ever opened. Give such a module `codes = true` or nothing, and name two sources |
| `live` | no | zones that change by themselves, such as a voltage or a counter |
| `zone_file` | no | name of a definition file in a PyPSADiag copy, when the unit comes in one kind |

Every module of a file has a name and a reply identifier (`rx`) of its own, and one `tx` serves one module only,
unless the modules have an `address`.

### One identifier for many units

BMW F and G series ask every control unit on the same identifier, `6F1`, through the gateway. Which unit is meant stands
in the first byte of the frame, before the length: that is the unit's address, the number a workshop tool shows next to
it (engine 12, gearbox 18). The unit answers on an identifier of its own, `600` plus the address, and puts `F1`, the
address of the tester, in front.

Such a module gets `tx = "6F1"`, `rx = "612"` and `address = "12"`. Several modules may share a `tx` when each has
an address and the addresses differ. A file in which one module of a `tx` has an address and another has none is
refused. So are the addresses `00` and `F1` (the tester's own), and on `6F1` an `rx` that is not `600` plus the
address. An address goes with three-digit identifiers only, and a module with one cannot have settings that can be
changed. A module with `safety = true` has no `identify` and no definitions, with an address or without one.

The adapter needs the command `ATCEA` for this (ELM327 version 1.4 or newer). One that does not know it gets an
error that says so, and the car is not asked.

A module that comes in several kinds has `[[modules.variants]]` blocks instead of `zone_file`, each with `sources`,
`origin` and `evidence`. How a unit shows its kind and how it is unlocked is known to the program for **PSA units
only**: the bytes of F080 below are where PSA puts them, and a `coding_key` is for the PSA answer to a seed. Units of
another brand need a change in the program first; open an issue. No two kinds of a module may fit the same unit.

| Field | Needed | Meaning |
|---|---|---|
| `name`, `zone_file` | yes | the kind, and its definition file |
| `parts` | one of the two ways | part numbers: bytes 1 to 5 of identifier F080 |
| `supplier` and `software` | one of the two ways | bytes 6 and 7, and bytes 19 to 22 of F080; both must match |
| `coding_key` | with settings | PSA only: the published number from which the unit's unlock answer follows. There is one attempt, so leave it out when the sources name several; the kind then cannot have settings |

## Settings that can be changed

They belong to one kind of unit, as `[[modules.variants.settings]]` with `sources`, `origin` and `evidence`, and can
be changed in the simulator only. A module with a 29-bit address cannot have any yet.

| Field | Needed | Meaning |
|---|---|---|
| `zone` | yes | the zone, four hex digits |
| `name`, `label` | yes | what a person types (a-z, 0-9 and _), and what it is in the car |
| `length` | yes | bytes in the whole zone, at most 4 |
| `byte`, `width` | no | where the setting starts, counted from 0, and how many bytes the mask covers; 0 and 1 when left out |
| `mask` | yes | the bits of this setting, in hex |
| `choices` | yes | at least two, each with a `name` (a-z, 0-9 and _) and a `value` in hex, where the mask is and not shifted |

Comfort, display, sound, lighting mood, locking, windows, mirrors, menus and phone mirroring are welcome. Airbags,
belts, brakes, stability, steering, driver assistance, immobiliser, keys, mileage, emissions, vehicle identity,
equipment and firmware are not: a test looks for their zones and for their words.

## What is never changed

The test can only find a zone that somebody wrote down. So before you add a setting, add the zones of that module that
your source names for the things above, as `[[never]]` blocks in `knowledge/never-changed.toml`, with `sources`,
`origin` and `evidence`:

| Field | Needed | Meaning |
|---|---|---|
| `profile`, `module` | yes | the `id` of the car's file, and the `name` of the module |
| `zone` | yes | the zone, four hex digits |
| `to` | no | the last zone, when the line is about a range |
| `why` | yes | what the zone is for, in a few words |

A line also counts for every other module that is read with the same definition file.

## A complete example

The car, addresses and links below are **invented**. Do not send these requests to a real car. The file would be
`knowledge/psa/pebble.toml`:

```toml
id = "psa-pebble"
name = "Pebble, 2019 to 2021 (invented)"
status = "unverified"
notes = "An invented car that shows how a file is written."
serial_note = "The body computer answers on OBD pins 6/14."

[[modules]]
name = "body"
label = "Body computer"
tx = "7A0"
rx = "7A8"
pins = "6/14"
safety = false
identify = ["F080"]
identity = ["F18C", "F190"]
codes = true
evidence = "documented"
origin = "MIT"
sources = ["https://example.com/pebble-notes/body.md"]

[[modules.variants]]
name = "BODY2"
zone_file = "BODY2.json"
parts = ["9999999980"]
coding_key = "1234"
evidence = "documented"
origin = "MIT"
sources = ["https://example.com/pebble-notes/body.md"]

[[modules.variants.settings]]
zone = "2100"
name = "welcome_light"
label = "Light when the car is unlocked"
length = 1
mask = "03"
choices = [
    { name = "off", value = "00" },
    { name = "short", value = "01" },
    { name = "long", value = "02" },
]
evidence = "reported"
origin = "own observation"
sources = ["https://example.com/test-reports/7"]

[[modules]]
name = "airbag"
label = "Airbag"
tx = "7B0"
rx = "7B8"
pins = "6/14"
codes = true
safety = true
evidence = "confirmed"
origin = "own observation"
sources = [
    "https://example.com/pebble-notes/airbag.md",
    "https://example.com/test-reports/12",
]

[modules.confirmed]
car = "Pebble"
year = 2020
adapter = "USB ELM327"
date = "2026-12-01"
report = "https://example.com/test-reports/12"
```

Its body computer has a setting, so `knowledge/never-changed.toml` gets a line:

```toml
[[never]]
profile = "psa-pebble"
module = "body"
zone = "2200"
to = "220F"
why = "seat belts"
evidence = "documented"
origin = "MIT"
sources = ["https://example.com/pebble-notes/body.md"]
```

## Try your file

1. Save it as `knowledge/<brand>/<family>.toml`, and add the lines for `knowledge/never-changed.toml`.
2. Run `cargo test knowledge`. It checks that the file loads, that every entry has a source, an origin and an evidence
   level, that identity zones are marked, that safety modules are, that no two entries can be mixed up, and that no
   setting is on the never-changed list. It cannot check that the entries are true.
3. Run `cargo run -- --profile <brand>-<family> profiles` and look for your car.

The simulator does not know your car, so reading its modules there ends with `NO DATA`, unless one of its own units has the
same address. Only a real car can confirm
an address; read [SAFETY.md](SAFETY.md) first.

## Definition files

What the bytes of a zone mean is read at run time from your own copy of
[PyPSADiag](https://github.com/Barracuda09/PyPSADiag). Those files are GPL-2.0, and no part of them may be added here.
