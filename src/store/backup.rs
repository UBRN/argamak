//! The file that `argamak backup` writes: the raw zones of one module, without identity data. It is
//! made for a person to keep and compare, so it is plain JSON. For a way back, see snapshots.

use crate::common::{MAX_FILE_BYTES, Source, clean, from_hex, parse_zone_id, read_bounded, stamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const FORMAT: u32 = 1;

/// More than any module has.
const MAX_ZONES: usize = 2000;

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

impl Backup {
    /// Writes a new file into `dir` and gives its path.
    pub fn write(&self, dir: &Path, taken_at: u64) -> Result<PathBuf, String> {
        let path = dir.join(format!(
            "{}-{}-{}-{}.json",
            self.profile,
            self.module,
            self.source.word(),
            stamp(taken_at)
        ));
        let text = encode(self)?;
        write_new(&path, &text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Ok(path)
    }
}

/// The file's bytes, refused if `load` would not accept them.
fn encode(backup: &Backup) -> Result<Vec<u8>, String> {
    let text = serde_json::to_vec_pretty(backup).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_FILE_BYTES || backup.zones.len() + backup.omitted.len() > MAX_ZONES {
        return Err("the backup would be too large to read back, so it was not written".into());
    }
    Ok(text)
}

/// Reads a backup, which may have been edited or damaged since it was written.
pub fn load_backup(path: &Path) -> Result<Backup, String> {
    let text = read_bounded(path).map_err(|e| format!("{} {e}", path.display()))?;
    // The parser's own message can quote the file, so only the place is given.
    let mut backup: Backup = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{} is not an argamak backup (line {}, column {})",
            path.display(),
            e.line(),
            e.column()
        )
    })?;
    let bad = |what: &str| format!("{} is damaged: {what}", path.display());
    if backup.argamak_backup != FORMAT {
        return Err(bad("unknown backup format"));
    }
    if backup.zones.len() + backup.omitted.len() > MAX_ZONES {
        return Err(bad("too many zones"));
    }
    let shape = |c: char| if c.is_ascii_digit() { '0' } else { c };
    if backup.time.chars().map(shape).collect::<String>() != "0000-00-00T00:00:00Z" {
        return Err(bad("bad time"));
    }
    let mut seen = BTreeSet::new();
    let mut id = |zone: &mut String| {
        let did = parse_zone_id(zone).ok_or_else(|| bad("bad zone id"))?;
        *zone = format!("{did:04X}");
        match seen.insert(did) {
            true => Ok(()),
            false => Err(bad("a zone appears twice")),
        }
    };
    for saved in &mut backup.zones {
        id(&mut saved.zone)?;
        match (&saved.raw, &saved.error) {
            (Some(raw), None) if from_hex(raw).is_some_and(|b| !b.is_empty()) => {}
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::utc;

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
}
