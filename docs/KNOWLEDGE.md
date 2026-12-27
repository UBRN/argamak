# Adding what you know about a car

Brand knowledge is data, not code: text files that someone who knows a car can read and write. You do not need Rust.
If editing a file is not your thing, open a "car knowledge" issue with the same information.

## Where it lives

Each car family is one file, `knowledge/<brand>/<family>.toml`. Every file there is built into the program by itself:
adding a car needs no code.

`knowledge/never-changed.toml` lists the zones that must stay as they are. It is a file of its own on purpose, so that
a mistake in a car's file is caught by something that was written apart from it.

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
| `reported` | a person says it worked, or went wrong, on a car |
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

One `[[modules]]` block for each control unit, with `sources`, `origin` and `evidence`:

| Field | Needed | Meaning |
|---|---|---|
| `name` | yes | short name, used in commands |
| `label` | yes | what it is in the car |
| `tx`, `rx` | yes | the CAN identifier it is asked on, and the one it answers on. Three hex digits (11-bit, up to 7FF) or eight (29-bit), both the same kind |
| `pins` | no | OBD connector pins, such as `"6/14"` |
| `identify` | no | identification identifiers to read, only from F080 to F1FF |
| `identity` | no | zones whose content must stay hidden, such as F190 (the VIN) and F18C (the serial number). Both are needed when the settings of the module can be read |
| `codes` | no | `true` if its fault codes may be read |
| `safety` | no | `true` for brakes, stability, steering, airbag and driver assistance. Give such a module `codes = true` or nothing, and name two sources |
| `live` | no | zones that change by themselves, such as a voltage or a counter |
| `zone_file` | no | name of a definition file in a PyPSADiag copy, when the unit comes in one kind |

A module that comes in several kinds has `[[modules.variants]]` blocks instead of `zone_file`, each with `sources`,
`origin` and `evidence`:

| Field | Needed | Meaning |
|---|---|---|
| `name`, `zone_file` | yes | the kind, and its definition file |
| `parts` | one of the two ways | part numbers: bytes 1 to 5 of identifier F080 |
| `supplier` and `software` | one of the two ways | bytes 6 and 7, and bytes 19 to 22 of F080; both must match |
| `coding_key` | with settings | the published number from which the unit's unlock answer follows. There is one attempt, so leave it out when the sources name several |

## Settings that can be changed

They belong to one kind of unit, as `[[modules.variants.settings]]` with `sources`, `origin` and `evidence`, and can
be changed in the simulator only.

| Field | Needed | Meaning |
|---|---|---|
| `zone` | yes | the zone, four hex digits |
| `name`, `label` | yes | what a person types (a-z, 0-9 and _), and what it is in the car |
| `length` | yes | bytes in the whole zone, at most 4 |
| `byte`, `width` | no | where the setting starts, counted from 0, and how many bytes the mask covers; 0 and 1 when left out |
| `mask` | yes | the bits of this setting, in hex |
| `choices` | yes | at least two, each with a `name` and a `value` in hex, where the mask is and not shifted |

Comfort, display, sound, lighting mood, locking, windows, mirrors, menus and phone mirroring are welcome. Airbags,
belts, brakes, stability, steering, driver assistance, immobiliser, keys, mileage, emissions, vehicle identity,
equipment and firmware are not: a test looks for their zones and for their words.

## A complete example

The car, addresses and links below are **invented**. Do not send these requests to a real car.

```toml
id = "example-pebble"
name = "Example Motors Pebble, 2019 to 2021 (invented)"
status = "unverified"
notes = "An invented car that shows how a file is written."
serial_note = "The body computer answers on OBD pins 6/14."

[[modules]]
name = "body"
label = "Body computer"
tx = "7A0"
rx = "7A8"
pins = "6/14"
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

## Try your file

1. Save it as `knowledge/<brand>/<family>.toml`.
2. Run `cargo test knowledge`. It checks that the file loads, that every entry has a source, an origin and an evidence
   level, that identity zones are marked, and that no setting is on the never-changed list. It cannot check that the
   entries are true.
3. Run `cargo run -- profiles` and look for your car.

The simulator does not know your car, so reading its modules there ends with `NO DATA`. Only a real car can confirm
an address; read [SAFETY.md](SAFETY.md) first.

## Definition files

What the bytes of a zone mean is read at run time from your own copy of
[PyPSADiag](https://github.com/Barracuda09/PyPSADiag). Those files are GPL-2.0, and no part of them may be added here.
