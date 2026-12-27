//! What a change needs from a control unit. The engine knows nothing else about cars.

use crate::common::ZoneId;
use crate::store::{FaultCode, FaultRead, UnitId, ZoneRead};
use std::collections::BTreeSet;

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

/// The fault codes that are active or stored, as far as they are known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaultList {
    /// Codes that two readings gave.
    pub codes: BTreeSet<FaultCode>,
    /// Codes that came, but not in two readings.
    pub seen_once: BTreeSet<FaultCode>,
    /// Why this is not known to be the whole list. Without a reason it is.
    pub doubt: Option<String>,
    /// The connection broke at it. What came before that is above.
    pub lost: Option<LinkLost>,
}

impl FaultList {
    /// As a snapshot holds it. That has no place for a list that is not known to be whole.
    pub fn kept(&self) -> FaultRead {
        match self.doubt {
            None => FaultRead::Codes(self.codes.clone()),
            Some(_) => FaultRead::NotAvailable,
        }
    }

    pub fn from_snapshot(kept: &FaultRead) -> FaultList {
        match kept {
            FaultRead::Codes(codes) => FaultList {
                codes: codes.clone(),
                ..FaultList::default()
            },
            FaultRead::NotAvailable => FaultList {
                doubt: Some("the snapshot has no list to rely on".into()),
                ..FaultList::default()
            },
        }
    }

    /// Every code that came at all.
    pub fn seen(&self) -> BTreeSet<FaultCode> {
        &self.codes | &self.seen_once
    }

    /// What a person has to know about a list that is not known to be whole, with the codes that came.
    pub fn note(&self) -> Option<String> {
        let doubt = self.doubt.as_ref()?;
        let seen: Vec<String> = self.seen().iter().map(ToString::to_string).collect();
        let seen = match seen.is_empty() {
            true => String::new(),
            false => format!("; codes that came: {}", seen.join(", ")),
        };
        Some(format!(
            "the list of fault codes was not certain: {doubt}{seen}"
        ))
    }

    /// The same where the codes are not what was asked for: only a code that nobody else will name counts.
    pub fn note_of_codes(&self) -> Option<String> {
        self.note().filter(|_| !self.seen_once.is_empty())
    }
}

pub trait Unit {
    fn identify(&mut self) -> Result<UnitId, LinkLost>;
    fn zones(&self) -> Vec<ZoneId>;
    fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost>;
    fn faults(&mut self) -> FaultList;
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
