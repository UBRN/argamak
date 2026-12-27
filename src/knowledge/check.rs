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
    let text = format!("{} {}", setting.name, setting.label).to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    for never in NEVER_WORDS {
        let hit = words.iter().any(|word| word.starts_with(never));
        need(!hit, &format!("\"{never}\" is never changed"));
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
        let names: BTreeSet<_> = variant.settings.iter().map(|s| (s.zone, &s.name)).collect();
        need(
            names.len() == variant.settings.len(),
            "a setting appears twice".into(),
        );
        for setting in &variant.settings {
            let zone = setting.zone;
            let listed = never
                .iter()
                .any(|n| n.is_for(&profile.id, &module.name) && n.zones().contains(&zone));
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
    for module in &profile.modules {
        found.extend(module_problems(profile, module, never));
        let settings = module.variants.iter().flat_map(|v| &v.settings);
        found.extend(settings.flat_map(setting_problems));
    }
    found
}

#[test]
fn every_built_in_file_keeps_the_rules() {
    let never = never_changed();
    assert!(FILES.len() >= 3, "the build script found the files");
    for ((path, _), profile) in FILES.iter().zip(all()) {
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

/// A small file that keeps the rules, to be spoiled.
const GOOD: &str = r#"
id = "example-pebble"
name = "Pebble"
status = "unverified"
notes = "Invented."

[[modules]]
name = "body"
label = "Body computer"
tx = "7A0"
rx = "7A8"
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
    let never: Vec<Never> = vec![Never {
        profile: "example-pebble".into(),
        module: "body".into(),
        zone: 0x2200,
        to: Some(0x22FF),
        why: "belts".into(),
        evidence: Evidence::Documented,
        origin: Origin::Mit,
        sources: vec!["https://example.com/never".into()],
        confirmed: None,
    }];
    match toml::from_str(text) {
        Ok(profile) => problems("example/pebble.toml", &profile, &never),
        Err(e) => vec![e.message().to_owned()],
    }
}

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
        ("status = ", "colour = \"red\"\nstatus = ", "colour"),
        (
            "label = \"Body computer\"",
            "label = \"Body computer\"\nsafety = true",
            "safety",
        ),
        ("parts = [\"9999999980\"]\n", "", "recognised"),
        ("id = \"example-pebble\"", "id = \"pebble\"", "brand"),
    ];
    for (from, to, why) in cases {
        let text = GOOD.replacen(from, to, 1);
        assert_ne!(text, GOOD, "{from}");
        let found = judged(&text).join("; ");
        assert!(found.contains(why), "{from} -> {to}: {found}");
    }
}

/// The example that people copy has to be a good one.
#[test]
fn the_example_in_the_document_keeps_the_rules() {
    let page = include_str!("../../docs/KNOWLEDGE.md");
    let example = page
        .split("```toml")
        .nth(1)
        .and_then(|rest| rest.split("```").next());
    assert_eq!(judged(example.unwrap()), [""; 0]);
}
