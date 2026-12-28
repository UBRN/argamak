//! Each rule of the knowledge files, tried on the built-in files and on spoiled ones.

use super::*;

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
    assert!(load("opel-corsa-d").unwrap().modules.is_empty());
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

/// Units that share one identifier are told apart by the address in the first data byte.
#[test]
fn modules_may_share_an_identifier_when_their_addresses_differ() {
    let unit = |name: &str, address: &str, rx: &str| {
        format!(
            "[[modules]]\nname = \"{name}\"\nlabel = \"{name}\"\ntx = \"6F1\"\nrx = \"{rx}\"\n{address}\n\
             safety = false\ncodes = true\nevidence = \"documented\"\norigin = \"fact\"\n\
             sources = [\"https://example.com/unit\"]\n"
        )
    };
    let head =
        "id = \"psa-pebble\"\nname = \"Pebble\"\nstatus = \"unverified\"\nnotes = \"Invented.\"\n";
    let with = |first: &str, second: &str, rx: &str| {
        let text = format!(
            "{head}{}{}",
            unit("one", first, "612"),
            unit("two", second, rx)
        );
        judged(&text).join("; ")
    };
    assert_eq!(with("address = \"12\"", "address = \"40\"", "640"), "");
    for (first, second, rx) in [
        ("address = \"12\"", "address = \"12\"", "640"),
        // one with and one without cannot be told apart
        ("address = \"12\"", "", "640"),
        ("", "address = \"40\"", "640"),
        // the reply identifier stays of one module only
        ("address = \"12\"", "address = \"40\"", "612"),
    ] {
        let found = with(first, second, rx);
        assert!(
            found.contains("one address"),
            "{first} {second} {rx}: {found}"
        );
    }
    for bad in [
        "address = \"123\"",
        "address = \"G1\"",
        "address = \"1\"",
        "address = 18",
    ] {
        assert!(!with(bad, "address = \"40\"", "640").is_empty(), "{bad}");
    }
    // Only an 11-bit identifier leaves room for it, and no settings are changed this way.
    let long = format!("{head}{}", unit("one", "address = \"12\"", "1F402E80"));
    let long = long.replace("6F1", "1DD01A01");
    assert!(
        judged(&long).join("; ").contains("11-bit"),
        "{:?}",
        judged(&long)
    );
    let changed = GOOD.replace("rx = \"7A8\"", "rx = \"7A8\"\naddress = \"12\"");
    let found = judged(&changed).join("; ");
    assert!(found.contains("cannot be changed"), "{found}");
}

/// The BMW units: every one with an address of its own, asked on 6F1, answering on 600 plus the
/// address, and seen answering in the recordings of two projects that have nothing to do with each
/// other.
#[test]
fn the_bmw_units_are_the_ones_two_recordings_show() {
    let wanted = [
        ("engine", 0x12),
        ("gearbox", 0x18),
        ("gateway", 0x10),
        ("body", 0x40),
        ("cluster", 0x60),
        ("head_unit", 0x63),
        ("climate", 0x78),
        ("roof", 0x56),
        ("dsc", 0x29),
        ("eps", 0x30),
        ("airbag", 0x01),
    ];
    let profile = load("bmw-fg").unwrap();
    let found: Vec<(&str, u8)> = profile
        .modules
        .iter()
        .map(|m| (m.name.as_str(), m.address.unwrap()))
        .collect();
    assert_eq!(found, wanted);
    for module in &profile.modules {
        let name = &module.name;
        assert_eq!(module.tx.to_string(), "6F1", "{name}");
        assert!(module.codes, "{name}");
        assert_eq!(module.origin, Origin::Fact, "{name}");
        assert_eq!(module.evidence, Evidence::Reported, "{name}");
        let recording = |s: &&String| s.contains(".pcapng") || s.contains("/tests/test_cases/");
        let owners: BTreeSet<&str> = module
            .sources
            .iter()
            .filter(recording)
            .filter_map(|s| s.split('/').nth(3))
            .collect();
        assert!(owners.len() >= 2, "{name}: {owners:?}");
        let safety = ["dsc", "eps", "airbag"].contains(&name.as_str());
        assert_eq!(module.safety, safety, "{name}");
        let ask: &[u16] = if safety {
            &[]
        } else {
            &[0xF101, 0xF150, 0xF18C]
        };
        assert_eq!(module.identify, ask, "{name}");
        let hidden: &[u16] = if safety { &[] } else { &[0xF18C, 0xF190] };
        assert_eq!(module.identity, hidden, "{name}");
    }
    assert!(profile.notes.contains("assumed"));
    assert!(profile.notes.contains("not through an ELM327"));
    for text in [&profile.notes, profile.obd_note.as_ref().unwrap()] {
        assert!(text.contains("locked car") && text.contains("alarm"));
    }
}

/// No unit of a MINI is listed, and its results say what they said before there were BMW units.
#[test]
fn a_mini_has_no_units_and_the_same_warnings() {
    let profile = load("mini-f").unwrap();
    assert!(profile.modules.is_empty() && profile.serial_note.is_none());
    assert!(profile.notes.contains("No control unit"));
    for text in [&profile.notes, profile.obd_note.as_ref().unwrap()] {
        assert!(text.contains("locked car") && text.contains("alarm"));
    }
}

/// 00 and F1 are no unit's address (F1 is the tester's own), and on 6F1 the reply identifier follows
/// from the address.
#[test]
fn an_address_that_cannot_be_a_units_is_rejected() {
    let with = |address: &str, rx: &str| {
        let text = format!(
            "id = \"psa-pebble\"\nname = \"Pebble\"\nstatus = \"unverified\"\nnotes = \"Invented.\"\n\
             [[modules]]\nname = \"one\"\nlabel = \"one\"\ntx = \"6F1\"\nrx = \"{rx}\"\n\
             address = \"{address}\"\nsafety = false\ncodes = true\nevidence = \"documented\"\n\
             origin = \"fact\"\nsources = [\"https://example.com/unit\"]\n"
        );
        judged(&text).join("; ")
    };
    assert_eq!(with("12", "612"), "");
    for (address, rx) in [("00", "600"), ("F1", "6F1")] {
        let found = with(address, rx);
        assert!(found.contains("no unit has the address"), "{found}");
    }
    for rx in ["613", "712"] {
        let found = with("12", rx);
        assert!(found.contains("600 plus the address"), "{rx}: {found}");
    }
}

/// The example that people copy has to be a good one.
#[test]
fn the_example_in_the_document_keeps_the_rules() {
    let page = include_str!("../../../docs/KNOWLEDGE.md");
    let mut examples = page.split("```toml").skip(1);
    let mut next = || examples.next().unwrap().split("```").next().unwrap();
    let (family, never) = (next(), next());
    let found = judged_with("psa/pebble.toml", family, never);
    assert_eq!(found, [""; 0]);
}
