//! Changes one setting of one control unit at a time, and says plainly what is known when that goes wrong.
//!
//! The order is always: snapshot, plan, a person types a phrase, conditions, journal, one write, read back, record.
//! `Err(Failure::Refused)` always means that this call sent no write. `Err(Failure::Unsettled)` comes from recover: it never
//! writes, but the earlier run may have. After a write was sent, the only sources of truth are
//! a read-back and the journal: an unknown outcome is never repeated, and never called a success or a failure.
//!
//! Two things excuse a difference in another zone, and they are kept apart:
//! - The profile knows that the zone changes by itself (clock, counters, mileage): `Rules::volatile`. This excuses only a
//!   new value of the same length, or another reason for having no data. Such a zone is never the target of a change.
//!   A difference between the two readings of a snapshot is not proof of a counter, because a bad link looks the same,
//!   so an unlisted zone stops the operation and is named.
//! - A person looked at the zones that an outcome named and accepts them: the `accepted` argument of recover. This excuses
//!   any difference, because without it the change could never be closed. It says nothing about later changes.
//!
//! The fault codes from before and after a change are compared only when both lists are known to be whole. A list that is
//! refused, contradicts itself or differs between its readings is never taken for one without new codes: the outcome says
//! why it is not known, names the codes that came all the same, and a restore goes no further.
//!
//! What the whole thing cannot do is in `LIMITS`. The engine below works on any `Unit` and `Vault`; `Workshop` is the only
//! way to it from outside, and works on the simulator only.

mod apply;
mod kind;
mod module_unit;
mod outcome;
mod plan;
mod recover;
mod refusal;
mod restoring;
mod rules;
mod setting;
mod settle;
mod snapshot;
#[cfg(test)]
mod tests;
mod unit;
mod vault;
mod view;
mod workshop;

pub use plan::Change;
pub use recover::{DISMISS_PHRASE, closing_phrase, recovery_phrase};
pub use view::{Applied, NewCodes, OpenChange, PlanView, Recovered, Restored, SnapshotView};
pub use workshop::{Approve, Workshop};

use apply::{Approval, apply, apply_each};
use kind::{Kind, Mark};
use outcome::{Holds, Outcome, Sent};
use plan::{Restore, phrase, plan, restore_plans, undo};
use recover::{close_unknown, needs_a_word, recover};
use refusal::{Failure, Refusal};
use unit::{Conditions, FaultList, LinkLost, Unit, WritableUnit, WriteAnswer};
use vault::{Disk, Vault, VaultError};

use crate::common::ZoneId;
use crate::knowledge::Field;
use std::collections::BTreeSet;

/// Name of the field in a plan that puts a whole zone back; its new choice is the name of the snapshot to take it from.
const WHOLE_ZONE: &str = "(whole zone)";

/// How long a plan may be applied. Long enough to read it, short enough that the car is still in the state it was made in.
const PLAN_SECONDS: u64 = 15 * 60;

/// To be shown before the first change of a unit.
pub const LIMITS: &str = "A snapshot restores settings. It cannot repair a unit that no longer answers. Counters and \
history cannot be undone: a unit may count or record every change, also the one that takes another back.";

/// `encode(field, zone bytes, choice name)`: the bytes of the zone with that choice, or the reason why not. It may refuse
/// the choice that the zone already holds.
type Encode = fn(&Field, &[u8], &str) -> Result<Vec<u8>, String>;

/// `decode(field, zone bytes)`: the name of the choice that the zone holds, or the reason why that is not certain.
type Decode = fn(&Field, &[u8]) -> Result<String, String>;

/// What may be changed in one kind of control unit, given by its profile.
#[derive(Clone)]
struct Rules {
    /// The rules count for no other unit.
    pub kind: Kind,
    pub fields: Vec<Field>,
    pub writable: BTreeSet<ZoneId>,
    /// Wins over `writable`.
    pub denied: BTreeSet<ZoneId>,
    /// Zones that hold serial numbers or the vehicle identity. Never planned.
    pub identity: BTreeSet<ZoneId>,
    /// Zones known to change by themselves. Never planned.
    pub volatile: BTreeSet<ZoneId>,
    pub encode: Encode,
    pub decode: Decode,
}

/// What the caller knows about this call.
#[derive(Clone)]
struct Context {
    /// Seconds since 1970.
    pub now: u64,
    /// Name for the snapshot this call takes; never used before.
    pub snapshot_name: String,
    pub tool_version: String,
    /// True when the unit is the simulator.
    pub simulated: bool,
}
