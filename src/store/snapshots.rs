//! Write-once snapshot files: a header line with a checksum, then the content as JSON.

use super::{Snapshot, Store, StoreError, UnitId, disk};
use crate::common::read_own;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use std::{fmt, fs, io};

const HEADER: &str = "argamak-snapshot-1";
const SUFFIX: &str = ".snapshot";

#[derive(Serialize, Deserialize)]
struct Body {
    /// Decided when the file was written; file times play no part.
    original: bool,
    snapshot: Snapshot,
}

/// Which of the two directories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Primary,
    Secondary,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Primary => "first",
            Side::Secondary => "second",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyFault {
    Missing,
    Unreadable(io::ErrorKind),
    /// The checksum or the content is wrong.
    Damaged,
}

impl fmt::Display for CopyFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CopyFault::Missing => f.write_str("missing"),
            CopyFault::Unreadable(kind) => write!(f, "unreadable ({kind})"),
            CopyFault::Damaged => f.write_str("damaged"),
        }
    }
}

pub struct Loaded {
    pub snapshot: Snapshot,
    /// True for the first snapshot the store took of this unit, if no change of it was on record then.
    pub original: bool,
    /// Set when only one copy was good. The caller has to tell the person.
    pub fault: Option<(Side, CopyFault)>,
}

/// One line of the list a person chooses from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub original: bool,
    pub taken_at: u64,
    pub profile: String,
    pub module: String,
    pub simulated: bool,
}

/// What the files of both directories say about one unit.
#[derive(Default)]
struct Survey {
    seen: bool,
    /// Some snapshot has no good copy, so it may be of any unit.
    unreadable: bool,
    /// Time taken and name of every file marked as the original.
    originals: Vec<(u64, String)>,
}

pub(super) fn is_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn encode(body: &Body) -> Result<Vec<u8>, StoreError> {
    let json = serde_json::to_vec(body).map_err(|_| StoreError::Encode)?;
    let mut bytes = format!("{HEADER} {:x}\n", Sha256::digest(&json)).into_bytes();
    bytes.extend(json);
    Ok(bytes)
}

/// The parser's message is dropped on purpose: it can quote identity data.
fn decode(bytes: &[u8]) -> Option<Body> {
    let mut parts = bytes.splitn(2, |&byte| byte == b'\n');
    let (first, json) = (parts.next()?, parts.next()?);
    let header = format!("{HEADER} {:x}", Sha256::digest(json));
    if first != header.as_bytes() {
        return None;
    }
    serde_json::from_slice(json).ok()
}

/// Writes one copy of a snapshot and reads it back.
fn write_copy(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
    let file = format!("{name}{SUFFIX}");
    match disk::write_new(dir, &file, bytes) {
        Err(StoreError::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists => {
            return Err(StoreError::Exists(name.into()));
        }
        written => written?,
    }
    let path = dir.join(&file);
    if read_own(&path).map_err(disk::failed("read back", &path))? != bytes {
        return Err(StoreError::ReadBack(name.into()));
    }
    Ok(())
}

impl Store {
    /// Writes the snapshot to both directories and reads both back. Returns whether it is the
    /// original of its unit: the first one, and taken before any change in the journal.
    ///
    /// `name` must not be made from identity data. A failed save can leave the name taken in one
    /// directory, so another name is needed to try again.
    ///
    /// Nothing is written, and the error is `OriginalUnknown`, for a unit without a readable
    /// snapshot while some snapshot file cannot be read: that file may be its original.
    pub fn save(&mut self, name: &str, snapshot: &Snapshot) -> Result<bool, StoreError> {
        if !is_name(name) {
            return Err(StoreError::BadName);
        }
        let file = format!("{name}{SUFFIX}");
        for dir in &self.dirs {
            let path = dir.join(&file);
            match path.symlink_metadata() {
                Ok(_) => return Err(StoreError::Exists(name.into())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(disk::failed("look at", &path)(error)),
            }
        }
        self.mend_snapshots()?;
        let survey = self.survey(&snapshot.unit, snapshot.simulated)?;
        // What is written here can never be changed, so it must not be a guess.
        if survey.unreadable && !survey.seen {
            return Err(StoreError::OriginalUnknown);
        }
        let body = Body {
            // After a change the unit no longer shows its first state, also when that snapshot is gone.
            original: !survey.seen && !self.has_change(&snapshot.unit, snapshot.simulated)?,
            snapshot: snapshot.clone(),
        };
        let bytes = encode(&body)?;
        if decode(&bytes).is_none_or(|read| read.snapshot != *snapshot) {
            return Err(StoreError::ReadBack(name.into()));
        }
        for dir in &self.dirs {
            write_copy(dir, name, &bytes)?;
        }
        Ok(body.original)
    }

    /// Writes the second copy of each snapshot that has one good copy and no other file, as after
    /// a save that failed halfway or a replaced directory. A file that is there is left as it is.
    pub(crate) fn mend_snapshots(&self) -> Result<(), StoreError> {
        for name in self.names()?.iter().filter(|name| is_name(name)) {
            match self.copies(name) {
                [Ok((bytes, _)), Err(CopyFault::Missing)] => {
                    write_copy(&self.dirs[1], name, &bytes)?;
                }
                [Err(CopyFault::Missing), Ok((bytes, _))] => {
                    write_copy(&self.dirs[0], name, &bytes)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Reads both copies. `simulated` says which source the caller is working with.
    pub fn load(&self, name: &str, simulated: bool) -> Result<Loaded, StoreError> {
        if !is_name(name) {
            return Err(StoreError::BadName);
        }
        let [primary, secondary] = self.copies(name);
        let (body, fault) = match (primary, secondary) {
            (Ok((first, body)), Ok((second, _))) => {
                if first != second {
                    return Err(StoreError::CopiesDiffer(name.into()));
                }
                (body, None)
            }
            (Ok((_, body)), Err(fault)) => (body, Some((Side::Secondary, fault))),
            (Err(fault), Ok((_, body))) => (body, Some((Side::Primary, fault))),
            (Err(CopyFault::Missing), Err(CopyFault::Missing)) => {
                return Err(StoreError::NotFound(name.into()));
            }
            (Err(primary), Err(secondary)) => {
                return Err(StoreError::NoGoodCopy {
                    name: name.into(),
                    primary,
                    secondary,
                });
            }
        };
        if body.snapshot.simulated != simulated {
            return Err(StoreError::WrongSource(name.into()));
        }
        Ok(Loaded {
            snapshot: body.snapshot,
            original: body.original,
            fault,
        })
    }

    /// Whether it is certain that no copy of this snapshot can be used again: each one is missing or damaged. A copy that
    /// cannot be read now, or a directory that is not there, is an error, because either may come back.
    pub fn is_lost(&self, name: &str) -> Result<bool, StoreError> {
        if !is_name(name) {
            return Err(StoreError::BadName);
        }
        for dir in &self.dirs {
            fs::metadata(dir).map_err(disk::failed("look at", dir))?;
        }
        let copies = self.copies(name);
        if copies.iter().any(Result::is_ok) {
            return Ok(false);
        }
        for (dir, copy) in self.dirs.iter().zip(copies) {
            if let Err(CopyFault::Unreadable(kind)) = copy {
                return Err(disk::failed("read a snapshot in", dir)(kind.into()));
            }
        }
        Ok(true)
    }

    /// The name and content of the original snapshot of a unit, or `None` if it has no snapshot and
    /// was never changed. `ChangedBefore` when what is left was taken after a change.
    pub fn original(
        &self,
        unit: &UnitId,
        simulated: bool,
    ) -> Result<Option<(String, Loaded)>, StoreError> {
        let survey = self.survey(unit, simulated)?;
        // More than one is possible only when directories of two stores were put together.
        match survey.originals.into_iter().min() {
            Some((_, name)) => {
                let loaded = self.load(&name, simulated)?;
                Ok(Some((name, loaded)))
            }
            None if survey.unreadable => Err(StoreError::OriginalUnknown),
            None if self.has_change(unit, simulated)? => Err(StoreError::ChangedBefore),
            None if survey.seen => Err(StoreError::OriginalUnknown),
            None => Ok(None),
        }
    }

    /// Every snapshot with a good copy: the originals first, then the newest.
    pub fn list(&self) -> Result<Vec<Listed>, StoreError> {
        let mut list = Vec::new();
        for name in self.names()?.into_iter().filter(|name| is_name(name)) {
            let good = self.copies(&name).into_iter().find_map(Result::ok);
            list.extend(good.map(|(_, body)| Listed {
                name,
                original: body.original,
                taken_at: body.snapshot.taken_at,
                profile: body.snapshot.unit.profile,
                module: body.snapshot.unit.module,
                simulated: body.snapshot.simulated,
            }));
        }
        list.sort_by(|a, b| {
            (b.original, b.taken_at, &b.name).cmp(&(a.original, a.taken_at, &a.name))
        });
        Ok(list)
    }

    /// The snapshots that have no good copy left, by name: they are there, but cannot be used.
    pub fn damaged(&self) -> Result<Vec<String>, StoreError> {
        let mut names: Vec<String> = self.names()?.into_iter().collect();
        names.retain(|name| !is_name(name) || self.copies(name).iter().all(Result::is_err));
        Ok(names)
    }

    /// `wanted`, or the same with a number behind it when a snapshot has that name already.
    pub fn free_name(&self, wanted: &str) -> Result<String, StoreError> {
        let taken = self.names()?;
        let numbered = (2..).map(|number| format!("{wanted}-{number}"));
        let mut names = std::iter::once(wanted.to_owned()).chain(numbered);
        Ok(names.find(|name| !taken.contains(name)).unwrap_or_default())
    }

    /// The bytes and content of each copy.
    fn copies(&self, name: &str) -> [Result<(Vec<u8>, Body), CopyFault>; 2] {
        self.dirs.each_ref().map(|dir| {
            let bytes =
                read_own(&dir.join(format!("{name}{SUFFIX}"))).map_err(|error| {
                    match error.kind() {
                        io::ErrorKind::NotFound => CopyFault::Missing,
                        kind => CopyFault::Unreadable(kind),
                    }
                })?;
            let body = decode(&bytes).ok_or(CopyFault::Damaged)?;
            Ok((bytes, body))
        })
    }

    /// The name of every snapshot file in either directory, also of one that was renamed to a
    /// name the store would not give. One of the two directories may be gone, not both.
    fn names(&self) -> Result<BTreeSet<String>, StoreError> {
        let mut names = BTreeSet::new();
        let mut one_is_gone = false;
        for dir in &self.dirs {
            let entries = match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound && !one_is_gone => {
                    one_is_gone = true;
                    continue;
                }
                Err(error) => return Err(disk::failed("list", dir)(error)),
            };
            for entry in entries {
                let file = entry.map_err(disk::failed("list", dir))?.file_name();
                // A name that is not UTF-8 is changed here, cannot be read, and so is reported.
                let file = file.to_string_lossy();
                if let Some(name) = file.strip_suffix(SUFFIX)
                    && !file.starts_with('.')
                {
                    names.insert(name.to_owned());
                }
            }
        }
        Ok(names)
    }

    fn survey(&self, unit: &UnitId, simulated: bool) -> Result<Survey, StoreError> {
        let mut survey = Survey::default();
        for name in self.names()? {
            let good: Vec<Body> = self
                .copies(&name)
                .into_iter()
                .filter_map(|copy| copy.ok().map(|(_, body)| body))
                .collect();
            survey.unreadable |= good.is_empty();
            for body in good {
                if body.snapshot.unit == *unit && body.snapshot.simulated == simulated {
                    survey.seen = true;
                    if body.original && is_name(&name) {
                        survey
                            .originals
                            .push((body.snapshot.taken_at, name.clone()));
                    } else if body.original {
                        // A renamed file cannot be loaded, but the original is still there.
                        survey.unreadable = true;
                    }
                }
            }
        }
        Ok(survey)
    }
}
