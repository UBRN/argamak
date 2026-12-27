//! The rules every knowledge file has to keep. A file without a source, an origin or an evidence
//! level does not even load; the rest is checked here. The program itself has no use for these
//! checks: they run with the tests, before a file is ever built in.

use super::*;
use std::collections::BTreeSet;

/// Words of things that are never changed, for settings that a list of zones would miss.
const NEVER_WORDS: [&str; 30] = [
    "airbag",
    "belt",
    "brake",
    "braking",
    "abs",
    "esp",
    "stability",
    "steer",
    "assist",
    "cruise",
    "limiter",
    "lane",
    "collision",
    "radar",
    "camera",
    "tyre",
    "immobili",
    "key",
    "mileage",
    "odometer",
    "emission",
    "vin",
    "serial",
    "firmware",
    "flash",
    "gearbox",
    "engine",
    "battery",
    "fitted",
    "presence",
];

/// Words of modules that only give their fault codes: airbags, brakes, stability, steering and driver
/// assistance. A short one has to be the whole word. The list cannot know every name, which is why each
/// module has to say `safety` itself.
const SAFETY_WORDS: [&str; 25] = [
    "airbag",
    "restraint",
    "srs",
    "belt",
    "brake",
    "braking",
    "abs",
    "esp",
    "esc",
    "stability",
    "steer",
    "eps",
    "assist",
    "cruise",
    "collision",
    "radar",
    "camera",
    "adas",
    "lane",
    "safety",
    "occupant",
    "acc",
    "dsc",
    "lidar",
    "parking",
];

fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.map(str::to_owned).collect()
}

/// The longest zone that fits into one frame together with the request to write it.
const LONGEST: usize = 4;

struct Entry<'a> {
    name: String,
    evidence: Evidence,
    sources: &'a [String],
    confirmed: &'a Option<Confirmed>,
}

fn entry_problems(entry: &Entry) -> Vec<String> {
    let mut found = Vec::new();
    let mut need = |fine: bool, what: &str| {
        if !fine {
            found.push(format!("{}: {what}", entry.name));
        }
    };
    let link = |text: &str| text.starts_with("https://") && !text.contains(char::is_whitespace);
    need(!entry.sources.is_empty(), "names no source");
    need(
        entry.sources.iter().all(|s| link(s)),
        "a source is not a link",
    );
    match entry.confirmed {
        Some(seen) => {
            let shape: String = seen
                .date
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            need(
                shape == "0000-00-00",
                "the date of the test is not like 2026-01-31",
            );
            need(
                (1990..2100).contains(&seen.year),
                "the year of the car is missing",
            );
            need(
                !seen.car.is_empty() && !seen.adapter.is_empty(),
                "the car or adapter is missing",
            );
            need(link(&seen.report), "the test report is not a link");
            need(
                entry.evidence == Evidence::Confirmed,
                "has a test, so it is \"confirmed\"",
            );
        }
        None => need(
            entry.evidence != Evidence::Confirmed,
            "\"confirmed\" needs a test",
        ),
    }
    found
}

fn setting_problems(setting: &Setting) -> Vec<String> {
    let mut found = Vec::new();
    let mut need = |fine: bool, what: &str| {
        if !fine {
            found.push(format!("setting {}: {what}", setting.name));
        }
    };
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    need(
        !setting.name.is_empty() && setting.name.chars().all(plain),
        "name: a-z, 0-9 and _ only",
    );
    need(
        (1..=LONGEST).contains(&setting.length),
        "the zone does not fit into one frame",
    );
    need(
        setting.width >= 1 && setting.byte + setting.width <= setting.length,
        "the setting is outside its zone",
    );
    let within = u64::MAX.checked_shr(64u32.saturating_sub(8 * setting.width as u32));
    need(
        setting.mask != 0 && within.is_some_and(|w| setting.mask <= w),
        "the mask is wrong",
    );
    let names: BTreeSet<&str> = setting.choices.iter().map(|c| c.name.as_str()).collect();
    let values: BTreeSet<u64> = setting.choices.iter().map(|c| c.bits).collect();
    need(names.len() >= 2, "needs two choices");
    need(
        names.len() == setting.choices.len(),
        "two choices have one name",
    );
    need(
        values.len() == setting.choices.len(),
        "two choices have one value",
    );
    need(
        names.iter().all(|n| !n.is_empty() && n.chars().all(plain)),
        "choices: a-z, 0-9 and _ only",
    );
    need(
        values.iter().all(|v| v & !setting.mask == 0),
        "a choice is outside the mask",
    );
    let words = words(&format!("{} {}", setting.name, setting.label));
    for never in NEVER_WORDS {
        let hit = words.iter().any(|word| word.starts_with(never));
        need(!hit, &format!("\"{never}\" is never changed"));
    }
    found
}

fn is_for_safety(module: &Module) -> bool {
    let words = words(&format!("{} {}", module.name, module.label));
    let named = |known: &str| {
        let mut words = words.iter();
        words.any(|word| word == known || (known.len() > 3 && word.starts_with(known)))
    };
    SAFETY_WORDS.into_iter().any(named)
}

fn definition_files(module: &Module) -> BTreeSet<&str> {
    let kinds = module.variants.iter().map(|kind| &kind.zone_file);
    let files = module.zone_file.iter().chain(kinds);
    files.map(String::as_str).collect()
}

/// The lines of the never-changed list that count for a module: its own, and those of every module
/// that is read with the same definitions, because a zone is the same thing there.
fn never_for<'a>(profile: &Profile, module: &Module, never: &'a [Never]) -> Vec<&'a Never> {
    let known = all().unwrap();
    let same_definitions = |line: &Never| {
        let named = known.iter().find(|p| p.id == line.profile);
        let named = named.and_then(|p| p.module(&line.module).ok());
        named.is_some_and(|m| !definition_files(m).is_disjoint(&definition_files(module)))
    };
    let mut lines: Vec<&Never> = never.iter().collect();
    lines.retain(|line| line.is_for(&profile.id, &module.name) || same_definitions(line));
    lines
}

/// Whether no unit can show both kinds: at some place they need different bytes.
fn told_apart(one: &Variant, other: &Variant) -> bool {
    one.marks().iter().any(|a| {
        let mut others = other.marks().into_iter();
        others.any(|b| b.first == a.first && !a.any_of.iter().any(|bytes| b.any_of.contains(bytes)))
    })
}

/// Pairs that a program could not tell apart: it would take the first one without a word.
fn doubles(profile: &Profile) -> Vec<String> {
    let mut found = Vec::new();
    let modules = &profile.modules;
    for (at, one) in modules.iter().enumerate() {
        for other in &modules[at + 1..] {
            if one.name.eq_ignore_ascii_case(&other.name) {
                found.push(format!("two modules are named {}", one.name));
            }
            if one.tx == other.tx || one.rx == other.rx {
                found.push(format!("{} and {} have one address", one.name, other.name));
            }
        }
        for (at, kind) in one.variants.iter().enumerate() {
            for other in &one.variants[at + 1..] {
                if kind.name.eq_ignore_ascii_case(&other.name) {
                    found.push(format!("two kinds are named {}", kind.name));
                } else if !told_apart(kind, other) {
                    let names = format!("{} and {}", kind.name, other.name);
                    found.push(format!("one unit can be both {names}"));
                }
            }
        }
    }
    found
}

fn module_problems(profile: &Profile, module: &Module, never: &[Never]) -> Vec<String> {
    let mut found = Vec::new();
    let mut need = |fine: bool, what: String| {
        if !fine {
            found.push(format!("module {}: {what}", module.name));
        }
    };
    need(
        module.tx.is_extended() == module.rx.is_extended(),
        "the two addresses are of different kinds".into(),
    );
    for zone in &module.identify {
        // identification identifiers only
        need(
            (0xF080..=0xF1FF).contains(zone),
            format!("{zone:04X} is no identification"),
        );
    }
    let decoded = module.zone_file.is_some() || !module.variants.is_empty();
    let hidden = module.marks_identity(0xF190) && module.marks_identity(0xF18C);
    need(
        !decoded || hidden,
        "zones can be read, so F190 and F18C must be marked".into(),
    );
    need(
        module.zone_file.is_none() || module.variants.is_empty(),
        "has one zone file and several kinds".into(),
    );
    need(
        !module.safety || (!decoded && module.identify.is_empty()),
        "a safety module gives fault codes only".into(),
    );
    need(
        module.safety || !is_for_safety(module),
        "by its name it needs safety = true".into(),
    );
    let never = never_for(profile, module, never);
    let changeable = module.variants.iter().any(|kind| !kind.settings.is_empty());
    need(
        !changeable || !never.is_empty(),
        "has settings, so never-changed.toml needs a line for it".into(),
    );
    need(
        !changeable || !module.tx.is_extended(),
        "settings of a module with a 29-bit address cannot be changed yet".into(),
    );
    for variant in &module.variants {
        let by_part = variant.parts.iter().all(|p| p.len() == 5) && !variant.parts.is_empty();
        let by_maker = !variant.supplier.is_empty()
            && variant.supplier.iter().all(|s| s.len() == 2)
            && !variant.software.is_empty()
            && variant.software.iter().all(|s| s.len() == 4);
        need(
            by_part != by_maker,
            format!("{}: how is it recognised?", variant.name),
        );
        need(
            variant.settings.is_empty() || variant.coding_key.is_some(),
            format!("{}: settings need a coding key", variant.name),
        );
        need(
            variant.coding_key.is_none() || profile.id.starts_with("psa-"),
            format!("{}: only PSA units are unlocked this way", variant.name),
        );
        let names: BTreeSet<_> = variant.settings.iter().map(|s| (s.zone, &s.name)).collect();
        need(
            names.len() == variant.settings.len(),
            "a setting appears twice".into(),
        );
        for setting in &variant.settings {
            let zone = setting.zone;
            let listed = never.iter().any(|line| line.zones().contains(&zone));
            need(
                !listed,
                format!("zone {zone:04X} is on the list of what is never changed"),
            );
            need(
                !module.marks_identity(zone) && !definitions::is_identification(zone),
                format!("zone {zone:04X} holds identity data"),
            );
            need(
                !module.live.contains(&zone),
                format!("zone {zone:04X} changes by itself"),
            );
        }
    }
    found
}

/// Everything that is wrong with one family file.
fn problems(path: &str, profile: &Profile, never: &[Never]) -> Vec<String> {
    let mut found = Vec::new();
    if path.trim_end_matches(".toml").replace('/', "-") != profile.id {
        found.push(format!("{path}: the id must be the brand and the family"));
    }
    if !["simulated", "unverified", "verified"].contains(&profile.status.as_str()) {
        found.push(format!("{path}: unknown status"));
    }
    if let Some(unit) = &profile.carplay_unit {
        if !path.starts_with("bmw/") && !path.starts_with("mini/") {
            found.push(format!("{path}: carplay_unit is for BMW and MINI only"));
        }
        if unit.is_empty() {
            found.push(format!("{path}: carplay_unit is empty"));
        }
    }
    let mut check = |name: String, evidence, sources, confirmed| {
        let entry = Entry {
            name,
            evidence,
            sources,
            confirmed,
        };
        found.extend(entry_problems(&entry));
    };
    for m in &profile.modules {
        check(
            format!("module {}", m.name),
            m.evidence,
            &m.sources,
            &m.confirmed,
        );
        for v in &m.variants {
            check(
                format!("variant {}", v.name),
                v.evidence,
                &v.sources,
                &v.confirmed,
            );
            for s in &v.settings {
                check(
                    format!("setting {}", s.name),
                    s.evidence,
                    &s.sources,
                    &s.confirmed,
                );
            }
        }
    }
    found.extend(doubles(profile));
    for module in &profile.modules {
        found.extend(module_problems(profile, module, never));
        let settings = module.variants.iter().flat_map(|v| &v.settings);
        found.extend(settings.flat_map(setting_problems));
    }
    found
}

#[test]
fn every_built_in_file_keeps_the_rules() {
    let never = never_changed().unwrap();
    assert!(FILES.len() >= 3, "the build script found the files");
    for ((path, _), profile) in FILES.iter().zip(all().unwrap()) {
        assert_eq!(problems(path, &profile, &never), [""; 0], "{path}");
    }
    for one in &never {
        let name = format!("never {:04X}", one.zone);
        let entry = Entry {
            name,
            evidence: one.evidence,
            sources: &one.sources,
            confirmed: &one.confirmed,
        };
        assert_eq!(entry_problems(&entry), [""; 0]);
        assert!(one.to.is_none_or(|to| to > one.zone) && !one.why.is_empty());
        let profile = load(&one.profile).unwrap();
        assert_eq!(profile.module(&one.module).unwrap().name, one.module);
    }
}

#[test]
fn what_the_profiles_offer() {
    let psa = load("psa-aee2010").unwrap();
    assert!(psa.module("BSI").is_ok());
    assert!(load("generic-obd").unwrap().module("bsi").is_err());
    for name in ["abs", "airbag", "steering"] {
        let module = psa.module(name).unwrap();
        assert!(module.safety && module.sources.len() >= 2, "{name}");
    }
    for module in load("volvo-spa").unwrap().modules {
        assert!(
            !module.codes && module.variants.is_empty(),
            "identification only"
        );
        assert!(module.sources.len() >= 2, "{}", module.name);
    }
    // A key is a detail between the program and the unit, not something to show.
    let shown = serde_json::to_string(&psa).unwrap();
    assert!(!shown.contains("B4E0") && !shown.contains("coding_key"));
}

/// What the car families offer. An address that only a list for other cars backs is left out, so
/// the names are spelled out.
#[test]
fn the_car_families_offer_only_what_their_sources_carry() {
    let names = |profile: &Profile| -> Vec<String> {
        profile.modules.iter().map(|m| m.name.clone()).collect()
    };
    let audi = [
        (
            "audi-mqb",
            &[
                "engine", "gearbox", "awd", "gateway", "cluster", "climate", "body", "steering",
            ][..],
        ),
        ("audi-b8", &["engine", "gearbox", "airbag", "steering"]),
        (
            "audi-c7",
            &["engine", "gearbox", "gateway", "cluster", "climate"],
        ),
    ];
    for (id, wanted) in audi {
        let profile = load(id).unwrap();
        assert_eq!(names(&profile), wanted, "{id}");
        // Whether a unit answers for its codes is mostly not known: the file has to say so.
        assert!(
            profile
                .notes
                .contains("assumed from the diagnostic standard"),
            "{id}"
        );
        for module in &profile.modules {
            assert!(
                !module.safety || module.sources.len() >= 2,
                "{id} {}",
                module.name
            );
            let weak = ["module_scan.dart", "ConnorHowell"];
            assert!(
                !module
                    .sources
                    .iter()
                    .any(|s| weak.iter().any(|w| s.contains(w))),
                "{id} {}",
                module.name
            );
        }
    }
    let mqb = load("audi-mqb").unwrap();
    // The all-wheel drive clutch acts on how the car holds the road.
    assert!(mqb.module("awd").unwrap().safety);
    assert!(mqb.module("body").unwrap().identify.is_empty());
    for name in ["cluster", "climate", "body"] {
        let module = mqb.module(name).unwrap();
        assert!(module.sources[0].contains("/OBDb/"), "{name}");
        assert_eq!(module.origin, Origin::Fact, "{name}");
        assert!(
            !module.sources.iter().any(|s| s.contains("CarVWID3")),
            "{name}"
        );
    }
    let c7 = load("audi-c7").unwrap();
    assert!(c7.notes.contains("gearbox and gateway units answer"));
    for name in ["engine", "gearbox"] {
        let module = c7.module(name).unwrap();
        // The unit never gave its serial number to the project that read this car.
        assert!(
            !module.identify.contains(&0xF18C) && module.marks_identity(0xF18C),
            "{name}"
        );
    }
    assert!(load("audi-b9").is_err());
    for id in ["opel-corsa-d", "bmw-fg", "mini-f"] {
        assert!(load(id).unwrap().modules.is_empty(), "{id}");
    }
    for id in ["bmw-fg", "mini-f"] {
        let profile = load(id).unwrap();
        assert!(profile.notes.contains("addressing"), "{id}");
        for text in [&profile.notes, profile.obd_note.as_ref().unwrap()] {
            assert!(
                text.contains("locked car") && text.contains("alarm"),
                "{id}"
            );
        }
    }
}

/// A small file that keeps the rules, to be spoiled.
const GOOD: &str = r#"
id = "psa-pebble"
name = "Pebble"
status = "unverified"
notes = "Invented."

[[modules]]
name = "body"
label = "Body computer"
tx = "7A0"
rx = "7A8"
safety = false
identity = ["F18C", "F190"]
evidence = "documented"
origin = "MIT"
sources = ["https://example.com/module"]

[[modules.variants]]
name = "One"
zone_file = "One.json"
parts = ["9999999980"]
coding_key = "1234"
evidence = "reported"
origin = "fact"
sources = ["https://example.com/variant"]

[[modules.variants.settings]]
zone = "2100"
name = "welcome_light"
label = "Welcome lighting"
length = 1
mask = "01"
choices = [{ name = "off", value = "00" }, { name = "on", value = "01" }]
evidence = "documented"
origin = "Apache-2.0"
sources = ["https://example.com/setting"]
"#;

fn judged(text: &str) -> Vec<String> {
    judged_at("psa/pebble.toml", text)
}

fn judged_at(path: &str, text: &str) -> Vec<String> {
    judged_with(path, text, NEVER)
}

fn judged_with(path: &str, text: &str, lines: &str) -> Vec<String> {
    let mut never = never_changed().unwrap();
    match never::parse(lines) {
        Ok(lines) => never.extend(lines),
        Err(e) => return vec![e.message().to_owned()],
    }
    match toml::from_str(text) {
        Ok(profile) => problems(path, &profile, &never),
        Err(e) => vec![e.message().to_owned()],
    }
}

/// Its line in the never-changed list.
const NEVER: &str = r#"
[[never]]
profile = "psa-pebble"
module = "body"
zone = "2200"
to = "22FF"
why = "belts"
evidence = "documented"
origin = "MIT"
sources = ["https://example.com/never"]
"#;

#[test]
fn an_entry_without_source_origin_or_evidence_is_rejected() {
    assert_eq!(judged(GOOD), [""; 0]);
    let lines: Vec<&str> = GOOD.lines().collect();
    let mut removed = 0;
    for (at, line) in lines.iter().enumerate() {
        let key = line.split(" =").next().unwrap_or_default();
        if ["evidence", "origin", "sources"].contains(&key) {
            let mut without = lines.clone();
            without.remove(at);
            let found = judged(&without.join("\n"));
            assert!(
                found.iter().any(|f| f.contains(key)),
                "line {at} {line}: {found:?}"
            );
            removed += 1;
        }
    }
    assert_eq!(removed, 9);
}

#[test]
fn a_bad_entry_is_rejected_for_what_is_wrong_with_it() {
    let cases = [
        ("\"MIT\"", "\"GPL-2.0\"", "GPL-2.0"),
        (
            "https://example.com/setting",
            "a friend told me",
            "not a link",
        ),
        (
            "sources = [\"https://example.com/setting\"]",
            "sources = []",
            "no source",
        ),
        ("\"reported\"", "\"confirmed\"", "needs a test"),
        ("\"2100\"", "\"2210\"", "never changed"),
        ("\"2100\"", "\"F18C\"", "identity"),
        (
            "identity = [\"F18C\", \"F190\"]",
            "identity = [\"F18C\"]",
            "F190",
        ),
        ("Welcome lighting", "Belt warning lamp", "belt"),
        ("welcome_light", "esp_off", "esp"),
        ("tx = \"7A0\"", "tx = \"8A0\"", "CAN address"),
        ("rx = \"7A8\"", "rx = \"1F402E80\"", "different kinds"),
        ("coding_key = \"1234\"\n", "", "coding key"),
        ("mask = \"01\"", "mask = \"00\"", "mask"),
        ("value = \"01\"", "value = \"02\"", "outside the mask"),
        ("length = 1", "length = 9", "one frame"),
        ("length = 1", "length = 1\nbyte = 1", "outside its zone"),
        ("name = \"on\"", "name = \"off\"", "one name"),
        // Nobody may forget to say it, whatever the module is called.
        ("safety = false\n", "", "safety"),
        ("status = ", "colour = \"red\"\nstatus = ", "colour"),
        ("safety = false", "safety = true", "gives fault codes only"),
        ("parts = [\"9999999980\"]\n", "", "recognised"),
        ("id = \"psa-pebble\"", "id = \"pebble\"", "brand"),
        (
            "label = \"Body computer\"",
            "label = \"Airbag and belts\"",
            "safety = true",
        ),
        ("name = \"body\"", "name = \"esp_unit\"", "safety = true"),
        ("name = \"body\"", "name = \"door\"", "never-changed.toml"),
        (
            "tx = \"7A0\"\nrx = \"7A8\"",
            "tx = \"1DD01A01\"\nrx = \"1F402E80\"",
            "29-bit",
        ),
    ];
    for (from, to, why) in cases {
        let text = GOOD.replacen(from, to, 1);
        assert_ne!(text, GOOD, "{from}");
        let found = judged(&text).join("; ");
        assert!(found.contains(why), "{from} -> {to}: {found}");
    }
}

/// Names that a workshop uses for modules that only give their fault codes.
#[test]
fn a_safety_module_is_noticed_by_its_common_names() {
    for (name, label) in [
        ("adas", "ADAS unit"),
        ("lane_keeping", "Lane keeping"),
        ("passive_safety", "Passive safety"),
        ("acc", "ACC"),
        ("dsc", "DSC"),
        ("parking", "Parking aid"),
        ("ocs", "Occupant sensing"),
        ("front", "Front lidar"),
    ] {
        let text = GOOD.replace("name = \"body\"", &format!("name = \"{name}\""));
        let text = text.replace("Body computer", label);
        let found = judged(&text).join("; ");
        assert!(found.contains("needs safety = true"), "{label}: {found}");
    }
}

/// A zone means the same in every car whose unit has the same definitions.
#[test]
fn the_never_changed_zones_of_a_unit_follow_its_definition_file() {
    let text = GOOD.replace("One.json", "BSI2010.json");
    assert_eq!(judged(&text), [""; 0]);
    // the switch for the passenger airbag of the PSA body computer
    let found = judged(&text.replace("\"2100\"", "\"2304\"")).join("; ");
    assert!(found.contains("never changed"), "{found}");
}

/// How a unit is unlocked is known for PSA only, and a wrong answer counts against the unit.
#[test]
fn a_coding_key_is_for_a_psa_unit() {
    let other = GOOD.replace("psa-pebble", "other-pebble");
    let found = judged_at("other/pebble.toml", &other).join("; ");
    assert!(found.contains("only PSA units"), "{found}");
}

/// Two entries that a program could not tell apart: the first one would silently win.
#[test]
fn entries_that_cannot_be_told_apart_are_rejected() {
    let at = |wanted: &str| GOOD.find(wanted).unwrap();
    let (module, variant) = (at("[[modules]]"), at("[[modules.variants]]"));
    let module = &GOOD[module..variant];
    let variant = &GOOD[variant..at("[[modules.variants.settings]]")];
    let with = |extra: String| judged(&format!("{GOOD}\n{extra}")).join("; ");
    let second = variant.replace("\"One\"", "\"Two\"");

    let found = with(module.replace("7A0", "7B0").replace("7A8", "7B8"));
    assert!(found.contains("two modules are named body"), "{found}");
    let found = with(module.replace("\"body\"", "\"door\""));
    assert!(found.contains("one address"), "{found}");

    let found = with(variant.replace("9999999980", "8888888880"));
    assert!(found.contains("two kinds are named One"), "{found}");
    let found = with(second.replace("One.json", "Two.json"));
    assert!(found.contains("One and Two"), "{found}");
    // A part number and a supplier are at different places, so one unit can show both.
    let by_maker = "supplier = [\"0003\"]\nsoftware = [\"00000434\"]";
    let found = with(second.replace("parts = [\"9999999980\"]", by_maker));
    assert!(found.contains("One and Two"), "{found}");
    assert_eq!(with(second.replace("9999999980", "8888888880")), "");
}

/// The head unit check is offered for two makes only.
#[test]
fn only_bmw_and_mini_name_a_head_unit_for_carplay() {
    let unit = "carplay_unit = \"HU_X\"\n\n[[modules]]";
    let text = GOOD.replacen("[[modules]]", unit, 1);
    let found = judged(&text).join("; ");
    assert!(found.contains("BMW and MINI only"), "{found}");
    for (path, brand) in [("bmw/pebble.toml", "bmw"), ("mini/pebble.toml", "mini")] {
        let text = text.replace("psa-pebble", &format!("{brand}-pebble"));
        let found = judged_at(path, &text).join("; ");
        assert!(!found.contains("BMW and MINI"), "{found}");
        let empty = judged_at(path, &text.replace("HU_X", "")).join("; ");
        assert!(empty.contains("carplay_unit is empty"), "{empty}");
    }
    for profile in all().unwrap() {
        let named = ["bmw-fg", "mini-f"].contains(&profile.id.as_str());
        let wanted = named.then_some("HU_ENTRYNAV2");
        assert_eq!(profile.carplay_unit.as_deref(), wanted, "{}", profile.id);
    }
}

/// The example that people copy has to be a good one.
#[test]
fn the_example_in_the_document_keeps_the_rules() {
    let page = include_str!("../../docs/KNOWLEDGE.md");
    let mut examples = page.split("```toml").skip(1);
    let mut next = || examples.next().unwrap().split("```").next().unwrap();
    let (family, never) = (next(), next());
    let found = judged_with("psa/pebble.toml", family, never);
    assert_eq!(found, [""; 0]);
}
