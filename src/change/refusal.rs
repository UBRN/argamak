//! Why something was not done, in words a person can act on. No zone bytes and no identification appear here.

use super::{LinkLost, Outcome, VaultError};
use crate::common::ZoneId;

/// Why a call stopped before it wrote anything. Whether an earlier run wrote is not said here: `Failure` adds that.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("{0}")]
    Link(#[from] LinkLost),
    #[error("the store failed: {0}")]
    Vault(#[from] VaultError),
    #[error("an earlier change of zone {0:04X} is still open; run recover first")]
    OpenChange(ZoneId),
    #[error("the unit gave no serial number, so it cannot be told apart from another one")]
    NoSerial,
    #[error(
        "the identification does not show a unit of the kind {0}; which zones are safe to change here is not known"
    )]
    OtherKind(String),
    #[error("this belongs to another module")]
    OtherModule,
    #[error("this belongs to another unit of the same kind, or the unit was updated since")]
    OtherUnit,
    #[error("data from the simulator and data from a vehicle cannot be mixed")]
    OtherSource,
    #[error("zone {0:04X} is on the deny list and is never changed")]
    Denied(ZoneId),
    #[error("zone {0:04X} holds identity data and is never changed")]
    Identity(ZoneId),
    #[error("zone {0:04X} changes by itself, so a change to it could not be checked")]
    Volatile(ZoneId),
    #[error("zone {0:04X} is not on the list of writable zones")]
    NotWritable(ZoneId),
    #[error("the unit or the snapshot has no data for zone {0:04X}")]
    NoZone(ZoneId),
    #[error("zone {zone:04X} has {count} settings named \"{field}\", expected exactly one")]
    FieldCount {
        zone: ZoneId,
        field: String,
        count: usize,
    },
    #[error("a plan changes one setting; to put a whole zone back, use restore")]
    WholeZone,
    #[error("zone {0:04X} has another length than its definition, which is for another version")]
    OtherLayout(ZoneId),
    #[error("the setting cannot be encoded: {0}")]
    Encoding(String),
    #[error("the present value of zone {zone:04X} could not be put back exactly: {reason}")]
    PresentValue { zone: ZoneId, reason: String },
    #[error("the new value of zone {0:04X} would change more than the chosen setting")]
    TouchesMore(ZoneId),
    #[error("the new value of zone {0:04X} has another length than the present one")]
    OtherLength(ZoneId),
    #[error("zone {0:04X} already holds this value")]
    AlreadySet(ZoneId),
    #[error(
        "two readings differ in {}; check the connection and try again. A zone that changes by itself has to be listed \
         in the profile",
        zone_list(.0)
    )]
    Unstable(Vec<ZoneId>),
    #[error("the snapshot read back from the store differs from what was saved")]
    SnapshotNotKept,
    #[error("the typed text is not \"{0}\"")]
    Phrase(String),
    #[error("the plan is expired or from the future; make a new one")]
    Expired,
    #[error("the plan does not match its snapshot and the rules of this module; make a new one")]
    AlteredPlan,
    #[error("zone {0:04X} changed since; make a new plan")]
    ChangedSince(ZoneId),
    #[error("the conditions for a change are not met: {0}")]
    Conditions(String),
    #[error("there is no verified change of this unit to undo")]
    NothingToUndo,
    #[error(
        "no snapshot shows this unit as it was before its first change here; name the snapshot to go back to"
    )]
    NoOriginal,
    #[error("no change is open, so there is nothing to close")]
    NothingOpen,
    #[error("snapshot {0} is not lost; run recover, which can still find out what the unit holds")]
    SnapshotNotLost(String),
}

/// Everything except a proven and recorded result.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    /// This call sent no write and left the journal as it was, or could not start its entry.
    #[error("nothing was written by this run: {0}")]
    Refused(#[from] Refusal),
    /// Recover stopped before it could look. An earlier run may have written, so no word about "nothing was written".
    #[error(
        "this run wrote nothing and settled nothing; whether an earlier change took effect is still unknown: {0}"
    )]
    Unsettled(Refusal),
    /// The journal entry was started. The outcome says what is known.
    #[error("{0}")]
    Ended(Box<Outcome>),
}

pub(super) fn zone_list(zones: &[ZoneId]) -> String {
    let names: Vec<String> = zones.iter().map(|zone| format!("{zone:04X}")).collect();
    format!("zone {}", names.join(", "))
}
