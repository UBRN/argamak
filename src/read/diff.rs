//! Compares two backups of one module, without any connection to a car.

use crate::common::{Source, from_hex, parse_zone_id};
use crate::knowledge;
use crate::knowledge::definitions::{self, Decoded, ZoneFile, zone_file};
use crate::store::backup::{Backup, Saved, load_backup};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Serialize)]
pub struct FieldChange {
    pub name: String,
    pub before: Decoded,
    pub after: Decoded,
}

#[derive(Serialize)]
pub struct Change {
    pub zone: String,
    /// `null` for a masked change: a name from a file can itself identify.
    pub name: Option<String>,
    pub masked: bool,
    pub before: Option<String>,
    pub after: Option<String>,
    pub fields: Vec<FieldChange>,
}

#[derive(Serialize)]
pub struct NotCompared {
    pub zone: String,
    pub reason: String,
}

#[derive(Serialize)]
pub struct Diff {
    /// "simulator", "vehicle", or "mixed" when the two files differ.
    pub source: &'static str,
    pub source_a: Source,
    pub source_b: Source,
    pub profile: String,
    pub module: String,
    pub time_a: String,
    pub time_b: String,
    pub compared: usize,
    pub changes: Vec<Change>,
    pub not_compared: Vec<NotCompared>,
    /// Identity zones, which no backup holds.
    pub never_saved: Vec<String>,
    pub notes: Vec<String>,
}

pub fn diff(a: &Path, b: &Path, zones_dir: Option<&Path>) -> Result<Diff, String> {
    let (a, b) = (load_backup(a)?, load_backup(b)?);
    if a.profile != b.profile || a.module != b.module {
        return Err("the two backups are of different modules".into());
    }
    let mut notes = Vec::new();
    let profile = knowledge::load(&a.profile)?;
    let module = profile.module(&a.module)?.clone();
    // Only definitions that both backups were made with may decode a change.
    let name = match &module.zone_file {
        Some(name) => Ok(name),
        None => module
            .variants
            .iter()
            .find(|v| Some(&v.name) == a.definitions.as_ref() && a.definitions == b.definitions)
            .map(|v| &v.zone_file)
            .ok_or_else(|| "the backups do not name the same known definitions".to_owned()),
    };
    let definitions: Option<ZoneFile> =
        match name.and_then(|name| zone_file(zones_dir, &module, name)) {
            Ok(file) => Some(file),
            Err(reason) => {
                notes.push(format!("raw values only: {reason}"));
                None
            }
        };
    if definitions.is_some()
        && [&a, &b]
            .iter()
            .any(|f| f.chosen_by.as_deref() == Some("person"))
    {
        notes.push("the definitions were named by a person, not shown by the module".into());
    }
    if a.source != b.source {
        notes.push("one backup is from the simulator and one from a vehicle".into());
    }

    let by_zone = |backup: Backup| -> BTreeMap<String, Saved> {
        let zones = backup.zones.into_iter();
        zones.map(|z| (z.zone.clone(), z)).collect()
    };
    let (source_a, source_b) = (a.source, b.source);
    let (time_a, time_b) = (a.time.clone(), b.time.clone());
    let omitted: Vec<String> = a
        .omitted
        .iter()
        .chain(&b.omitted)
        .map(|o| o.zone.clone())
        .collect();
    let (profile_id, module_name) = (a.profile.clone(), module.name.clone());
    let (first, second) = (by_zone(a), by_zone(b));
    let all: BTreeSet<&String> = first.keys().chain(second.keys()).collect();

    let mut compared = 0;
    let mut changes = Vec::new();
    let mut not_compared = Vec::new();
    for zone in all {
        let did = parse_zone_id(zone).ok_or("a backup has a bad zone id")?;
        let entries = [first.get(zone), second.get(zone)];
        let names = entries.iter().flatten().map(|z| z.name.as_str());
        let definition = definitions.as_ref().and_then(|file| file.zones.get(&did));
        // A backup holds no identity data, but a file can be edited.
        let data = |z: &Saved| z.raw.as_deref().and_then(from_hex).unwrap_or_default();
        let masked = definitions::is_identification(did)
            || module.marks_identity(did)
            || definition.is_some_and(|d| d.looks_like_identity(did))
            || names.clone().any(definitions::has_identity_word)
            || entries
                .iter()
                .flatten()
                .any(|z| definitions::data_looks_like_identity(&data(z)));
        let looks_identity = |text: &str| definitions::data_looks_like_identity(text.as_bytes());
        let side = |entry: Option<&Saved>, which: &str| match entry {
            Some(Saved { raw: Some(raw), .. }) => Ok(raw.clone()),
            Some(Saved { error, .. }) => {
                let error = error.as_deref().unwrap_or_default();
                Err(match masked || looks_identity(error) {
                    true => format!("not read in the {which} backup"),
                    false => format!("not read in the {which} backup: {error}"),
                })
            }
            None => Err(format!("not in the {which} backup")),
        };
        let pair = side(entries[0], "first").and_then(|x| Ok((x, side(entries[1], "second")?)));
        let (before, after) = match pair {
            Ok(pair) => pair,
            Err(reason) => {
                not_compared.push(NotCompared {
                    zone: zone.clone(),
                    reason,
                });
                continue;
            }
        };
        compared += 1;
        let (old, new) = (from_hex(&before), from_hex(&after));
        let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
        if old == new {
            continue;
        }
        let fields = match definition {
            Some(definition) if !masked => definition
                .decode(&old)
                .into_iter()
                .zip(definition.decode(&new))
                .filter(|(x, y)| x != y)
                .map(|(before, after)| FieldChange {
                    name: before.name.clone(),
                    before,
                    after,
                })
                .collect(),
            _ => Vec::new(),
        };
        let name = names.clone().next_back().unwrap_or_default();
        changes.push(Change {
            zone: zone.clone(),
            name: (!masked).then(|| name.to_owned()),
            masked,
            before: (!masked).then_some(before),
            after: (!masked).then_some(after),
            fields,
        });
    }

    let decoded = changes.iter().any(|change| !change.fields.is_empty());
    notes.extend(profile.unverified_note().filter(|_| decoded));

    let never_saved: BTreeSet<String> = omitted
        .into_iter()
        .filter(|zone| !first.contains_key(zone) && !second.contains_key(zone))
        .collect();

    Ok(Diff {
        source: if source_a == source_b {
            source_a.word()
        } else {
            "mixed"
        },
        source_a,
        source_b,
        profile: profile_id,
        module: module_name,
        time_a,
        time_b,
        compared,
        changes,
        not_compared,
        never_saved: never_saved.into_iter().collect(),
        notes,
    })
}
