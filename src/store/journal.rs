//! The change journal and the attempt log. Both are files that are only ever added to.
//!
//! A journal line is a checksum, a space and a record as JSON. Any other line, such as the end of
//! a write that was cut off, counts as an open entry until it is dismissed.
//!
//! Each copy is meant to hold every line. A line that only one has is added to the other.

use super::{ChangeState, Plan, Store, StoreError, UnitId, disk};
use crate::common::ZoneId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Slot;
use std::fs;

pub(crate) const JOURNAL: &str = "journal.log";
pub(crate) const LOG: &str = "attempts.jsonl";

type LineDigest = [u8; 32];

#[derive(Serialize, Deserialize)]
enum Record {
    Begin {
        seq: u64,
        plan: Box<Plan>,
    },
    Mark {
        seq: u64,
        state: ChangeState,
    },
    /// Settles one damaged line, named by its checksum in hex.
    Dismiss {
        line: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EntryId(Key);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Change(u64),
    Damaged(LineDigest),
}

pub enum Entry {
    Change {
        id: EntryId,
        state: ChangeState,
        plan: Box<Plan>,
    },
    /// A torn or damaged line. What it said is lost, so it counts as open.
    Damaged { id: EntryId },
}

impl Entry {
    fn id(&self) -> EntryId {
        match self {
            Entry::Change { id, .. } | Entry::Damaged { id } => *id,
        }
    }

    fn is_open(&self) -> bool {
        match self {
            Entry::Change { state, .. } => !is_settled(*state),
            Entry::Damaged { .. } => true,
        }
    }
}

fn is_settled(state: ChangeState) -> bool {
    matches!(
        state,
        ChangeState::Verified | ChangeState::NotChanged | ChangeState::ClosedUnknown
    )
}

/// One line of the attempt log. It has no place for identity data.
#[derive(Serialize)]
pub struct Attempt<'a> {
    pub at: u64,
    pub action: &'static str,
    pub simulated: bool,
    /// The module name from the profile.
    pub module: &'a str,
    #[serde(serialize_with = "as_digits")]
    pub zone: ZoneId,
    pub field: &'a str,
    pub old_choice: &'a str,
    pub new_choice: &'a str,
    /// A fixed text, so that nothing read from a unit can get in.
    pub outcome: &'static str,
}

fn as_digits<S: serde::Serializer>(zone: &ZoneId, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format!("{zone:04X}"))
}

/// The lines of one copy. A cut off last line is read as it will look once something is written
/// after it.
fn lines(bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    bytes
        .split_inclusive(|&byte| byte == b'\n')
        .map(|chunk| match chunk.strip_suffix(b"\n") {
            Some(line) => line.to_vec(),
            None => [chunk, b"~"].concat(),
        })
}

/// Both journal copies put together.
#[derive(Default)]
struct Journal {
    begins: BTreeMap<u64, Box<Plan>>,
    /// The furthest state marked for each change. A settled state is final, and two different
    /// settled states for one change are a conflict.
    marks: BTreeMap<u64, ChangeState>,
    /// How often each damaged line occurs, and how often each was dismissed.
    damaged: BTreeMap<LineDigest, u32>,
    dismissed: BTreeMap<String, u32>,
    /// The highest number any record names, so that no number is used twice.
    last_seq: u64,
}

impl Journal {
    /// Adds one copy. Records are united. The same damaged line, or the same dismissal, in both
    /// copies counts once.
    fn add(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let mut damaged: BTreeMap<LineDigest, u32> = BTreeMap::new();
        let mut dismissed: BTreeMap<String, u32> = BTreeMap::new();
        for line in lines(bytes) {
            match parse(&line) {
                Some(Record::Begin { seq, plan }) => {
                    self.last_seq = self.last_seq.max(seq);
                    match self.begins.entry(seq) {
                        Slot::Vacant(slot) => {
                            slot.insert(plan);
                        }
                        Slot::Occupied(slot) => {
                            if *slot.get() != plan {
                                return Err(StoreError::JournalConflict(seq));
                            }
                        }
                    }
                }
                Some(Record::Mark { seq, state }) => {
                    self.last_seq = self.last_seq.max(seq);
                    let known = self.marks.entry(seq).or_insert(state);
                    if !is_settled(*known) {
                        *known = state;
                    } else if is_settled(state) && state != *known {
                        return Err(StoreError::JournalConflict(seq));
                    }
                }
                Some(Record::Dismiss { line }) => one_more(&mut dismissed, line),
                None => one_more(&mut damaged, Sha256::digest(&line).into()),
            }
        }
        keep_highest(&mut self.damaged, damaged);
        keep_highest(&mut self.dismissed, dismissed);
        Ok(())
    }

    fn is_dismissed(&self, digest: &LineDigest) -> bool {
        self.damaged.get(digest).is_some_and(|count| {
            self.dismissed
                .get(&hex(digest))
                .is_some_and(|done| done >= count)
        })
    }

    fn entries(self) -> Vec<Entry> {
        let damaged: Vec<Entry> = self
            .damaged
            .keys()
            .filter(|digest| !self.is_dismissed(digest))
            .map(|&digest| Entry::Damaged {
                id: EntryId(Key::Damaged(digest)),
            })
            .collect();
        let marks = self.marks;
        let changes = self.begins.into_iter().map(|(seq, plan)| {
            let state = marks.get(&seq).copied().unwrap_or(ChangeState::Intended);
            Entry::Change {
                id: EntryId(Key::Change(seq)),
                state,
                plan,
            }
        });
        changes.chain(damaged).collect()
    }
}

fn one_more<K: Ord>(counts: &mut BTreeMap<K, u32>, key: K) {
    let count = counts.entry(key).or_default();
    *count = count.saturating_add(1);
}

fn keep_highest<K: Ord>(all: &mut BTreeMap<K, u32>, copy: BTreeMap<K, u32>) {
    for (key, count) in copy {
        let highest = all.entry(key).or_default();
        *highest = count.max(*highest);
    }
}

fn hex(digest: &LineDigest) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse(line: &[u8]) -> Option<Record> {
    let (checksum, json) = line.split_at_checked(64)?;
    let json = json.strip_prefix(b" ")?;
    if checksum != hex(&Sha256::digest(json).into()).as_bytes() {
        return None;
    }
    serde_json::from_slice(json).ok()
}

impl Store {
    /// Reads both copies. Both have to be there.
    fn journal(&self) -> Result<Journal, StoreError> {
        let mut journal = Journal::default();
        for dir in &self.dirs {
            let path = dir.join(JOURNAL);
            journal.add(&fs::read(&path).map_err(disk::failed("read", &path))?)?;
        }
        Ok(journal)
    }

    /// Adds to each copy the lines that only the other has, as after a directory was replaced or
    /// a write reached one copy only. The two together say the same before and after.
    pub(crate) fn mend_journals(&self) -> Result<(), StoreError> {
        match self.journal() {
            // Copies that disagree are left as they are. Every later read reports it.
            Err(StoreError::JournalConflict(_)) => return Ok(()),
            other => other?,
        };
        let [first, second] = self.dirs.each_ref().map(|dir| dir.join(JOURNAL));
        let read = |path| fs::read(path).map_err(disk::failed("read", path));
        let (in_first, in_second) = (read(&first)?, read(&second)?);
        for (target, has, other) in [
            (&first, &in_first, &in_second),
            (&second, &in_second, &in_first),
        ] {
            let mut held: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
            for line in lines(has) {
                one_more(&mut held, line);
            }
            for line in lines(other) {
                match held.get_mut(&line) {
                    Some(count @ 1..) => *count = count.saturating_sub(1),
                    _ => disk::append_line(target, &line)?,
                }
            }
        }
        Ok(())
    }

    /// Every change ever recorded, oldest first, followed by the damaged lines still open.
    pub fn entries(&self) -> Result<Vec<Entry>, StoreError> {
        Ok(self.journal()?.entries())
    }

    pub fn open_entries(&self) -> Result<Vec<Entry>, StoreError> {
        let mut entries = self.entries()?;
        entries.retain(Entry::is_open);
        Ok(entries)
    }

    /// Whether a change of this unit was ever started, however it ended. A damaged line cannot say whose it was and does
    /// not count.
    pub(crate) fn has_change(&self, unit: &UnitId, simulated: bool) -> Result<bool, StoreError> {
        let begins = self.journal()?.begins;
        Ok(begins
            .values()
            .any(|plan| plan.unit == *unit && plan.simulated == simulated))
    }

    /// Records a change before it is made. The caller may write only after `Ok`.
    ///
    /// After an error the entry may be in one copy, and then it is open.
    pub fn begin(&mut self, plan: &Plan) -> Result<EntryId, StoreError> {
        let journal = self.journal()?;
        let seq = journal
            .last_seq
            .checked_add(1)
            .ok_or(StoreError::NoFreeNumber)?;
        if journal.entries().iter().any(Entry::is_open) {
            return Err(StoreError::ChangeOpen);
        }
        self.record(&Record::Begin {
            seq,
            plan: Box::new(plan.clone()),
        })?;
        Ok(EntryId(Key::Change(seq)))
    }

    /// Says what became of an open entry. `Unknown` leaves it open. A damaged line can only be
    /// settled, with any of the settled states, once the caller has looked at the unit.
    ///
    /// A mark that returned an error can be repeated.
    pub fn mark(&mut self, id: EntryId, state: ChangeState) -> Result<(), StoreError> {
        let journal = self.journal()?;
        let settled_already = is_settled(state)
            && match id.0 {
                Key::Change(seq) => journal.marks.get(&seq) == Some(&state),
                Key::Damaged(digest) => journal.is_dismissed(&digest),
            };
        if settled_already {
            // The earlier call may have failed after it reached one copy.
            return self.mend_journals();
        }
        if !journal
            .entries()
            .iter()
            .any(|entry| entry.id() == id && entry.is_open())
        {
            return Err(StoreError::NotOpen);
        }
        let record = match id.0 {
            Key::Change(seq) if state != ChangeState::Intended => Record::Mark { seq, state },
            Key::Damaged(digest) if is_settled(state) => Record::Dismiss { line: hex(&digest) },
            _ => return Err(StoreError::BadState),
        };
        self.record(&record)
    }

    pub fn log(&mut self, attempt: &Attempt<'_>) -> Result<(), StoreError> {
        let line = serde_json::to_vec(attempt).map_err(|_| StoreError::Encode)?;
        disk::append_line(&self.dirs[0].join(LOG), &line)
    }

    fn record(&self, record: &Record) -> Result<(), StoreError> {
        let json = serde_json::to_vec(record).map_err(|_| StoreError::Encode)?;
        let checksum = hex(&Sha256::digest(&json).into());
        let line = [checksum.as_bytes(), b" ", &json].concat();
        for dir in &self.dirs {
            disk::append_line(&dir.join(JOURNAL), &line)?;
        }
        Ok(())
    }
}
