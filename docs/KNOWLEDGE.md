# Adding what you know about a car

Brand knowledge is data, not code: text files that someone who knows a car can read and write. You do not need Rust.
If editing a file is not your thing, open a "car knowledge" issue with the same information.

## Where it lives

Today each car family is one file, `profiles/<id>.toml`, built into the program.

**Planned**, and not there yet (see [DESIGN.md](DESIGN.md), "Shape for readers and contributors"):
`knowledge/<brand>/<family>.toml`, with the origin and evidence level as fields that a test checks, settings and
features next to the modules, and no Rust change to add a car. Today's files have no such fields, so you write
origin and evidence as comments.

## What every entry needs

**A source link.** Where can someone else check this? An `https` link to a public page or file. For something you saw
on your own car, open a "car test report" issue and use its link. Without a source, leave the entry out. Never fill
in an address that you guessed or worked out by analogy.

**A licence-safe origin.** Say what the source is allowed to be used for: your own observation, or the source's
licence (MIT, Apache-2.0, BSD). Do not copy tables or files from GPL, AGPL, Creative Commons or unlicensed
projects. The licence rule is in [CONTRIBUTING.md](../CONTRIBUTING.md).

**An evidence level.**

| Level | Means |
|---|---|
| `documented` | a public source says it |
| `reported` | a person says it worked on a car |
| `confirmed` | seen on a car, with car, model year, adapter and date in a test report |

**No personal data.** No VIN, licence plate, serial number, name or location, also not in comments, example values or
the pages you link to on your own.

## The fields

The file:

| Field | Needed | Meaning |
|---|---|---|
| `id` | yes | short name, used with `--profile`; the same as the file name |
| `name` | yes | the cars, as an owner would say it |
| `status` | yes | `unverified` for anything new; `verified` only after reports from real cars |
| `notes` | yes | what a user should know |
| `serial_note` | no | wiring advice, shown with results from a real car |

One `[[modules]]` block for each control unit:

| Field | Needed | Meaning |
|---|---|---|
| `name` | yes | short name, used in commands |
| `label` | yes | what it is in the car |
| `tx`, `rx` | yes | the CAN identifier it is asked on, and the one it answers on. Three hex digits (11-bit, up to 7FF) or eight (29-bit), both the same kind |
| `sources` | yes | links for the addresses |
| `pins` | no | OBD connector pins, such as `"6/14"` |
| `identify` | no | identification identifiers to read, only from F080 to F1FF |
| `codes` | no | `true` if its fault codes may be read |
| `zone_file` | no | name of a definition file in a PyPSADiag copy, when the unit comes in one kind |

A module that comes in several kinds has `[[modules.variants]]` blocks instead of `zone_file`: `name`,
`zone_file`, `supplier` (bytes 6 and 7 of identifier F080), `software` (bytes 19 to 22) and `source`. Both must
match before definitions are used.

`[[modules.fields]]` with `identity = true` marks an identifier whose value must stay hidden. A module with
definitions must mark at least F190 (the VIN) and F18C (the serial number). Mark them for any module that reads them.

Brakes, stability, steering, airbag and driver assistance are safety modules. Give them `codes = true` or nothing:
no `identify`, no definitions. Name two sources for each.

## A complete example

The car, addresses and links below are **invented**. Do not send these requests to a real car.

```toml
# Origin: own observation and an MIT licensed project (invented for this example).
id = "example-pebble"
name = "Example Motors Pebble, 2019 to 2021 (invented)"
status = "unverified"
notes = "An invented car that shows how a profile is written."
serial_note = "The body computer answers on OBD pins 6/14."

# Evidence: documented. The linked file names both addresses.
[[modules]]
name = "body"
label = "Body computer"
tx = "7A0"
rx = "7A8"
pins = "6/14"
identify = ["F080", "F18C"]
codes = true
sources = ["https://example.com/pebble-notes/body.md"]

[[modules.fields]]
zone = "F18C"
identity = true

# Evidence: confirmed. Pebble 2020, USB ELM327 adapter, 2026-12-01 (invented).
[[modules]]
name = "airbag"
label = "Airbag"
tx = "7B0"
rx = "7B8"
pins = "6/14"
codes = true
sources = [
    "https://example.com/pebble-notes/airbag.md",
    "https://example.com/test-reports/12",
]
```

## Try your file

1. Save it as `profiles/<id>.toml`.
2. Add it to the list at the top of [src/profile.rs](../src/profile.rs): one `include_str!` line, and raise the
   number in `[&str; 3]` by one. A maintainer can do this step for you.
3. Run `cargo test`. It checks that the file loads, that addresses and links are well formed, and that identity
   zones are marked. It cannot check that they are true.
4. Run `cargo run -- profiles` and look for your car.

The simulator does not know your car, so reading its modules there ends with `NO DATA`. Only a real car can confirm
an address; read [SAFETY.md](SAFETY.md) first.

## Settings and definition files

Settings definitions cannot be contributed yet. Argamak reads them at run time from your own copy of
[PyPSADiag](https://github.com/Barracuda09/PyPSADiag); those files are GPL-2.0 and no part of them may be added here.
