//! The rules every knowledge file has to keep. A file without a source, an origin or an evidence
//! level does not even load; the rest is checked here. The program itself has no use for these
//! checks: they run with the tests, before a file is ever built in.

use super::*;
use std::collections::BTreeSet;

mod tests;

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
            // One identifier serves several units only when each of them has an address of its own.
            let told_apart = one.address.zip(other.address).is_some_and(|(a, b)| a != b);
            if one.rx == other.rx || (one.tx == other.tx && !told_apart) {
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
    need(
        module.address.is_none() || !(module.tx.is_extended() || module.rx.is_extended()),
        "an address byte goes with 11-bit identifiers only".into(),
    );
    if let Some(address) = module.address {
        need(
            !matches!(address, 0x00 | 0xF1),
            format!("no unit has the address {address:02X}"),
        );
        let answer = CanId::standard(0x600 + u16::from(address));
        need(
            module.tx != CanId::standard(0x6F1) || module.rx == answer,
            "on 6F1 the reply identifier is 600 plus the address".into(),
        );
    }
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
    need(
        !changeable || module.address.is_none(),
        "settings of a module behind an address byte cannot be changed yet".into(),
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
