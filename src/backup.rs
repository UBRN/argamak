//! Saving the raw zones of a module to a new file, and comparing two such files.

use crate::module::{Definitions, Raw, read_bounded};
use crate::ops::{self, Config, Source};
use crate::profile;
use crate::transport::Transport;
use crate::zones::{self, Decoded, ZoneFile, clean};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FORMAT: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct Saved {
    pub zone: String,
    pub name: String,
    pub session: Option<String>,
    pub raw: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Omitted {
    pub zone: String,
    pub reason: String,
}

/// One identification identifier of the module.
#[derive(Debug, Serialize, Deserialize)]
pub struct Identification {
    pub id: String,
    pub raw: Option<String>,
    pub error: Option<String>,
}

/// The file written by `backup`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Backup {
    pub argamak_backup: u32,
    /// The version of the program that wrote the file.
    #[serde(default)]
    pub version: String,
    pub source: Source,
    pub profile: String,
    pub module: String,
    /// For a module that comes in several kinds: the kind whose definitions
    /// were used, and who chose it.
    #[serde(default)]
    pub definitions: Option<String>,
    #[serde(default)]
    pub chosen_by: Option<String>,
    /// What the module said about itself.
    #[serde(default)]
    pub identification: Vec<Identification>,
    pub time: String,
    pub zones: Vec<Saved>,
    pub omitted: Vec<Omitted>,
}

#[derive(Serialize)]
pub struct Written {
    pub source: Source,
    pub profile: String,
    pub module: String,
    pub file: PathBuf,
    /// The definitions that listed the zones, and who chose them.
    pub definitions: Definitions,
    pub saved: usize,
    pub failed: usize,
    /// Every zone was read and the module was left as it was found.
    pub complete: bool,
    pub omitted: Vec<Omitted>,
    pub notes: Vec<String>,
}

/// Year, month and day of a day number counted from 1970-01-01.
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A UTC time as "2026-01-31T09:05:00Z".
fn utc(seconds: u64) -> String {
    let (year, month, day) = date((seconds / 86_400) as i64);
    let of_day = seconds % 86_400;
    let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Writes `bytes` to a file that did not exist, readable by the owner only.
/// The file appears complete or not at all.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let written = file
        .set_permissions(Permissions::from_mode(0o600))
        .and_then(|()| file.write_all(bytes))
        .and_then(|()| file.sync_all())
        // Unlike a rename, a hard link fails if the name is taken.
        .and_then(|()| fs::hard_link(&temporary, path));
    let _ = fs::remove_file(&temporary);
    written
}

pub fn save(
    config: &Config,
    transport: Box<dyn Transport>,
    module_name: &str,
    dir: &Path,
) -> Result<Written, String> {
    let plan = ops::plan_zones(config, module_name, None)?;
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let mut opened = plan.open(config, transport)?;
    let (module, file) = (opened.module, &opened.file);
    let definitions = opened.definitions;

    let hidden = "identity data is not saved";
    let mut identification = Vec::new();
    let mut identified = opened.identified.take();
    for did in module
        .identify
        .iter()
        .filter_map(|d| zones::parse_zone_id(d))
    {
        let read = identified.take_if(|raw| raw.did == did);
        let data = read.unwrap_or_else(|| opened.session.read(did)).data;
        let secret = module.marks_identity(did)
            || zones::is_identification(did)
            || matches!(&data, Ok(data) if zones::data_looks_like_identity(data));
        let (raw, error) = match data {
            Ok(_) if secret => (None, Some(hidden.to_owned())),
            Ok(data) => (Some(ops::hex(&data)), None),
            Err(error) => (None, Some(error)),
        };
        identification.push(Identification {
            id: format!("{did:04X}"),
            raw,
            error,
        });
    }
    let mut omitted = Vec::new();
    let mut dids = Vec::new();
    for (&did, zone) in &file.zones {
        // Identity zones are not even read.
        if ops::is_identity(module, did, zone) {
            omitted.push(Omitted {
                zone: format!("{did:04X}"),
                reason: hidden.into(),
            });
        } else {
            dids.push(did);
        }
    }

    let reads: Vec<Raw> = dids.iter().map(|&did| opened.session.read(did)).collect();
    let read = opened.session.close()?;
    let mut saved = Vec::new();
    for raw in reads {
        let zone = format!("{:04X}", raw.did);
        let (data, error) = match raw.data {
            Ok(data) if zones::data_looks_like_identity(&data) => {
                omitted.push(Omitted {
                    zone,
                    reason: hidden.into(),
                });
                continue;
            }
            Ok(data) => (Some(ops::hex(&data)), None),
            Err(error) => (None, Some(error)),
        };
        saved.push(Saved {
            zone,
            name: file.zones[&raw.did].name.clone(),
            session: raw.session.map(str::to_owned),
            raw: data,
            error,
        });
    }
    let good = saved.iter().filter(|z| z.raw.is_some()).count();
    if good == 0 {
        let mut error = "no zone could be read, so no backup was written".to_owned();
        if let Some(cleanup) = read.cleanup {
            error = format!("{error}; {cleanup}");
        }
        return Err(error);
    }
    let failed = saved.len() - good;

    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "the system clock is before 1970")?
        .as_secs();
    let backup = Backup {
        argamak_backup: FORMAT,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        source: read.source,
        profile: config.profile.id.clone(),
        module: module.name.clone(),
        chosen_by: definitions
            .variant
            .as_ref()
            .map(|_| definitions.chosen_by.to_owned()),
        definitions: definitions.variant.clone(),
        identification,
        time: utc(seconds),
        zones: saved,
        omitted: omitted.clone(),
    };
    let stamp = backup.time.replace(['-', ':', 'Z'], "").replace('T', "-");
    let path = dir.join(format!(
        "{}-{}-{}-{stamp}.json",
        backup.profile,
        backup.module,
        backup.source.word()
    ));
    let text = encode(&backup)?;
    write_new(&path, &text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(Written {
        definitions,
        source: backup.source,
        profile: backup.profile,
        module: backup.module,
        file: path,
        saved: good,
        failed,
        complete: failed == 0 && read.cleanup.is_none(),
        omitted,
        notes: read.notes,
    })
}

/// The file's bytes, refused if `load` would not accept them.
fn encode(backup: &Backup) -> Result<Vec<u8>, String> {
    let text = serde_json::to_vec_pretty(backup).map_err(|e| e.to_string())?;
    if text.len() as u64 > zones::MAX_FILE_BYTES
        || backup.zones.len() + backup.omitted.len() > zones::MAX_ZONES
    {
        return Err("the backup would be too large to read back, so it was not written".into());
    }
    Ok(text)
}

// ---- diff -----------------------------------------------------------------------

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

/// Reads a backup, which may have been edited or damaged since it was written.
fn load(path: &Path) -> Result<Backup, String> {
    let text = read_bounded(path).map_err(|e| format!("{} {e}", path.display()))?;
    // The parser's own message can quote the file, so only the place is given.
    let mut backup: Backup = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{} is not a argamak backup (line {}, column {})",
            path.display(),
            e.line(),
            e.column()
        )
    })?;
    let bad = |what: &str| format!("{} is damaged: {what}", path.display());
    if backup.argamak_backup != FORMAT {
        return Err(bad("unknown backup format"));
    }
    if backup.zones.len() + backup.omitted.len() > zones::MAX_ZONES {
        return Err(bad("too many zones"));
    }
    let shape = |c: char| if c.is_ascii_digit() { '0' } else { c };
    if backup.time.chars().map(shape).collect::<String>() != "0000-00-00T00:00:00Z" {
        return Err(bad("bad time"));
    }
    let mut seen = BTreeSet::new();
    let mut id = |zone: &mut String| {
        let did = zones::parse_zone_id(zone).ok_or_else(|| bad("bad zone id"))?;
        *zone = format!("{did:04X}");
        match seen.insert(did) {
            true => Ok(()),
            false => Err(bad("a zone appears twice")),
        }
    };
    for saved in &mut backup.zones {
        id(&mut saved.zone)?;
        match (&saved.raw, &saved.error) {
            (Some(raw), None) if bytes(raw).is_some_and(|b| !b.is_empty()) => {}
            (None, Some(_)) => {}
            _ => return Err(bad("a zone needs either data or an error")),
        }
        saved.name = clean(&saved.name);
        saved.error = saved.error.as_deref().map(clean);
    }
    for omitted in &mut backup.omitted {
        id(&mut omitted.zone)?;
    }
    Ok(backup)
}

fn bytes(text: &str) -> Option<Vec<u8>> {
    text.split_whitespace()
        .map(|pair| match pair.len() {
            2 if pair.bytes().all(|b| b.is_ascii_hexdigit()) => u8::from_str_radix(pair, 16).ok(),
            _ => None,
        })
        .collect()
}

/// Compares two backups of one module without any connection to a car.
pub fn diff(a: &Path, b: &Path, zones_dir: Option<&Path>) -> Result<Diff, String> {
    let (a, b) = (load(a)?, load(b)?);
    if a.profile != b.profile || a.module != b.module {
        return Err("the two backups are of different modules".into());
    }
    let mut notes = Vec::new();
    let profile = profile::load(&a.profile)?;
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
        match name.and_then(|name| ops::zone_file(zones_dir, &module, name)) {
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
        let did = zones::parse_zone_id(zone).ok_or("a backup has a bad zone id")?;
        let entries = [first.get(zone), second.get(zone)];
        let names = entries.iter().flatten().map(|z| z.name.as_str());
        let definition = definitions.as_ref().and_then(|file| file.zones.get(&did));
        // A backup holds no identity data, but a file can be edited.
        let data = |z: &Saved| z.raw.as_deref().and_then(bytes).unwrap_or_default();
        let masked = zones::is_identification(did)
            || module.marks_identity(did)
            || definition.is_some_and(|d| d.looks_like_identity(did))
            || names.clone().any(zones::has_identity_word)
            || entries
                .iter()
                .flatten()
                .any(|z| zones::data_looks_like_identity(&data(z)));
        let looks_identity = |text: &str| zones::data_looks_like_identity(text.as_bytes());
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
        let (old, new) = (bytes(&before), bytes(&after));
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

#[cfg(test)]
mod tests {
    use super::{Backup, FORMAT, Saved, Source, encode, utc, write_new};

    #[test]
    fn a_backup_too_large_to_read_back_is_refused() {
        let zone = |number: usize| Saved {
            zone: format!("{number:04X}"),
            name: "x".into(),
            session: None,
            raw: Some("00 ".repeat(1024)),
            error: None,
        };
        let backup = |zones| Backup {
            argamak_backup: FORMAT,
            version: String::new(),
            source: Source::Simulator,
            profile: "psa-aee2010".into(),
            module: "bsi".into(),
            definitions: None,
            chosen_by: None,
            identification: Vec::new(),
            time: utc(0),
            zones: (0..zones).map(zone).collect(),
            omitted: Vec::new(),
        };
        assert!(encode(&backup(1000)).is_ok());
        assert!(encode(&backup(1400)).is_err_and(|e| e.contains("too large")));
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let path = std::env::temp_dir().join(format!("argamak-new-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        write_new(&path, b"first").unwrap();
        assert!(write_new(&path, b"second").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn utc_times() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(utc(1_798_761_600), "2027-01-01T00:00:00Z");
    }
}
