//! What a change needs from a control unit. The engine knows nothing else about cars.

use crate::common::ZoneId;
use crate::store::{FaultRead, UnitId, ZoneRead};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conditions {
    pub millivolts: Option<u32>,
    pub speed_kmh: Option<u16>,
    pub engine_rpm: Option<u16>,
}

/// The connection is gone or uncertain. Nothing more may be sent on it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the connection is uncertain: {0}")]
pub struct LinkLost(pub String);

pub trait Unit {
    fn identify(&mut self) -> Result<UnitId, LinkLost>;
    fn zones(&self) -> Vec<ZoneId>;
    fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost>;
    fn faults(&mut self) -> Result<FaultRead, LinkLost>;
    fn conditions(&mut self) -> Result<Conditions, LinkLost>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteAnswer {
    Accepted,
    /// A definite refusal by the unit; nothing was stored.
    Refused {
        code: u8,
    },
}

/// Only the simulator implements this. `Err` means the outcome is unknown.
pub trait WritableUnit: Unit {
    fn unlock(&mut self) -> Result<WriteAnswer, LinkLost>;
    fn write(&mut self, zone: ZoneId, bytes: &[u8]) -> Result<WriteAnswer, LinkLost>;
}
