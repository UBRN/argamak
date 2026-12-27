//! Snapshots, the change journal and the attempt log, kept on disk for one process at a time.
//!
//! Snapshots and the journal are kept in both directories. The two have no different roles for
//! them, so an open change is still found when one directory is lost or the two are swapped.
//! The attempt log and the plans that wait for a person are kept in the first directory only.
//!
//! Opening the store, and saving, copy what only one directory holds into the other, so that a
//! replaced directory or a write that failed halfway does not leave a single copy. Nothing that is
//! there is changed.
//!
//! Identity data is inside snapshot and journal files, which are private to the user (mode 0600).
//! It is never in a file name, an error or the log.
//!
//! # What "durable" means here
//!
//! Every write is followed by `File::sync_all`, on the file and, where a name is new, on the
//! directory. On Apple systems the standard library implements it with `fcntl(F_FULLFSYNC)`, which
//! asks the drive to empty its write cache. A plain `fsync` on macOS only hands the data to the
//! drive. A file system that cannot do the full flush answers with an error, and the error is
//! returned. What is not promised: a drive or USB bridge may claim a flush it did not do; reading
//! a file back is answered from the system cache, so it shows what the system holds and not what is
//! on the medium; and two directories on one disk do not protect against losing that disk.

pub mod backup;
mod disk;
mod journal;
mod plans;
mod record;
mod snapshots;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub use journal::{Attempt, Entry, EntryId};
pub use record::{ChangeState, FaultCode, FaultRead, Plan, Snapshot, UnitId, ZoneRead};
pub use snapshots::{CopyFault, Listed, Loaded, Side};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the two store directories are the same place")]
    SameDirectory,
    #[error("another process is using the store")]
    InUse,
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error(
        "a name of a snapshot or plan is 1 to 100 ASCII letters, digits, '-', '_' or '.', not starting with '.'"
    )]
    BadName,
    #[error("a snapshot named {0} already exists, and nothing is overwritten")]
    Exists(String),
    #[error("there is no snapshot named {0}")]
    NotFound(String),
    #[error("no good copy of snapshot {name}: the first is {primary}, the second is {secondary}")]
    NoGoodCopy {
        name: String,
        primary: CopyFault,
        secondary: CopyFault,
    },
    #[error("both copies of snapshot {0} are intact but they differ")]
    CopiesDiffer(String),
    #[error("snapshot {0} is from the other source (simulator or vehicle)")]
    WrongSource(String),
    #[error("snapshot {0} did not read back as written")]
    ReadBack(String),
    #[error(
        "which snapshot is the original of this unit cannot be told; look for damaged or renamed \
         snapshot files in the store"
    )]
    OriginalUnknown,
    #[error(
        "no snapshot here shows this unit as it was before its first change; an older one may be in a backup of the store"
    )]
    ChangedBefore,
    #[error("a change is still open and has to be recovered first")]
    ChangeOpen,
    #[error("there is no open journal entry with this id")]
    NotOpen,
    #[error("this journal entry cannot be marked with this state")]
    BadState,
    #[error("the two journal copies disagree about change {0}")]
    JournalConflict(u64),
    #[error("the journal has no free change number")]
    NoFreeNumber,
    #[error("there is no plan named {0}; make one first")]
    NoPlan(String),
    #[error("the file of plan {0} is damaged; make a new plan")]
    DamagedPlan(String),
    #[error("a record could not be encoded")]
    Encode,
}

/// The open store. The locks are held until it is dropped or the process ends.
pub struct Store {
    dirs: [PathBuf; 2],
    _locks: [File; 2],
}

impl Store {
    /// Opens the store, making missing directories. Fails if another process holds either one.
    pub fn open(primary: &Path, secondary: &Path) -> Result<Store, StoreError> {
        let (primary, first) = disk::directory(primary)?;
        let (secondary, second) = disk::directory(secondary)?;
        if first == second {
            return Err(StoreError::SameDirectory);
        }
        let locks = [disk::lock(&primary)?, disk::lock(&secondary)?];
        for dir in [&primary, &secondary] {
            disk::ensure_file(&dir.join(journal::JOURNAL))?;
        }
        disk::ensure_file(&primary.join(journal::LOG))?;
        let store = Store {
            dirs: [primary, secondary],
            _locks: locks,
        };
        store.mend_journals()?;
        store.mend_snapshots()?;
        Ok(store)
    }
}
