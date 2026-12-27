//! What is kept about a control unit and about a change: the records in snapshots, plans and the
//! journal.

use crate::common::{ZoneId, fault_code};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// What a control unit says about itself: raw identification answers by identifier.
/// Holds serial numbers, so it has no `Display` and must never be printed or logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitId {
    pub profile: String,
    pub module: String,
    pub answers: BTreeMap<ZoneId, Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneRead {
    Bytes(Vec<u8>),
    /// The unit answered that it does not have or does not give this zone.
    NotAvailable {
        code: u8,
    },
    /// The unit answers for other zones, but not a word for this one.
    Silent,
}

/// A fault code of one control unit: two bytes for the code, one for the kind of fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FaultCode(pub [u8; 3]);

/// As workshops write it, for example `B1003-00`.
impl fmt::Display for FaultCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [high, low, kind] = self.0;
        write!(f, "{}-{kind:02X}", fault_code(high, low))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FaultRead {
    /// Every code that is active or stored. Empty only when the unit gave a complete, empty list.
    Codes(BTreeSet<FaultCode>),
    /// The unit does not give its fault codes, or not all that are asked for.
    NotAvailable,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tool_version: String,
    /// Seconds since 1970, given by the caller.
    pub taken_at: u64,
    pub unit: UnitId,
    /// True when the data came from the simulator.
    pub simulated: bool,
    pub zones: BTreeMap<ZoneId, ZoneRead>,
    /// To tell later which fault codes are new. They are never put back.
    pub faults: FaultRead,
}

/// Exactly one field of one zone, bound to one unit and one snapshot.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub unit: UnitId,
    /// True when the unit is the simulator. Kept here so that it is known without the snapshot.
    pub simulated: bool,
    pub zone: ZoneId,
    pub field: String,
    pub old_choice: String,
    pub new_choice: String,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
    pub snapshot: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeState {
    /// Recorded, nothing confirmed. Set before the first byte is sent.
    Intended,
    /// Read back and equal to the plan; every other zone unchanged, or its difference accepted by a person.
    Verified,
    /// Read back and equal to the old bytes.
    NotChanged,
    /// The unit could not be read, or holds something that is neither old nor new.
    Unknown,
    /// Closed by a person without proof, because the snapshot is lost. What the unit holds was not established.
    ClosedUnknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_code_is_written_as_workshops_write_it() {
        let text = |bytes| FaultCode(bytes).to_string();
        assert_eq!(text([0x90, 0x03, 0x00]), "B1003-00");
        assert_eq!(text([0x01, 0x71, 0x13]), "P0171-13");
        assert_eq!(text([0x7F, 0xFF, 0xFF]), "C3FFF-FF");
        assert_eq!(text([0xC1, 0x23, 0x08]), "U0123-08");
    }
}
