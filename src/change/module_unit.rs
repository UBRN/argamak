//! A control unit behind an adapter, as the engine needs it. Every doubt about a reply is a lost
//! connection here: the engine then stops, and says what is known.

use super::{Conditions, LinkLost, Unit, WritableUnit, WriteAnswer};
use crate::car::{
    ChangeRequest, Closed, Config, ElmError, FAULT_MASK, Request, Session, decode_module_codes,
};
use crate::common::ZoneId;
use crate::knowledge::{Module, SERIAL_NUMBER, VARIANT_IDENTIFIER, Variant};
use crate::link::ChangeTransport;
use crate::store::{FaultCode, FaultRead, UnitId, ZoneRead};
use std::collections::BTreeMap;

/// Refusals that say "not now". They do not tell whether the unit has the zone.
const NOT_NOW: [u8; 4] = [0x21, 0x25, 0x7E, 0x7F];

/// Engine speed and vehicle speed in standard OBD-II.
const ENGINE_SPEED: u8 = 0x0C;
const VEHICLE_SPEED: u8 = 0x0D;

pub(super) struct ModuleUnit<'a> {
    session: Session<'a, dyn ChangeTransport>,
    profile: &'a str,
    module: &'a Module,
    /// The kind it identified itself as.
    pub variant: &'a Variant,
    coding_key: u16,
    /// Every zone that is read before and after a change.
    pub zones: Vec<ZoneId>,
}

impl<'a> ModuleUnit<'a> {
    /// Opens the unit and asks which kind it is: what may be changed depends on that.
    pub fn open(
        config: &'a Config,
        link: Box<dyn ChangeTransport>,
        module: &'a Module,
    ) -> Result<ModuleUnit<'a>, String> {
        let mut session = Session::open(config, link, module)?;
        let shown = session.read(VARIANT_IDENTIFIER);
        let variant = match &shown.data {
            Ok(data) => module.variant_of(data).ok_or_else(|| {
                "its identification (F080) matches no known kind; nothing of it can be changed"
                    .to_owned()
            }),
            Err(unread) => Err(format!("F080 could not be read ({})", unread.reason)),
        };
        let named = |reason: String| format!("module {}: {reason}", module.name);
        let variant = match variant {
            Ok(variant) => variant,
            Err(reason) => return Err(session.give_up(named(reason))),
        };
        let Some(coding_key) = variant.coding_key else {
            let reason = format!("nothing is known that may be changed in a {}", variant.name);
            return Err(session.give_up(named(reason)));
        };
        Ok(ModuleUnit {
            session,
            profile: &config.profile.id,
            module,
            variant,
            coding_key,
            zones: Vec::new(),
        })
    }

    /// Puts the unit back into its default session.
    pub fn close(self) -> Result<Closed, String> {
        self.session.close()
    }

    fn engine_value(&mut self, pid: u8) -> Result<Option<Vec<u8>>, LinkLost> {
        let value = self.session.engine_value(pid);
        unless_uncertain(value)
    }
}

fn lost(error: impl ToString) -> LinkLost {
    LinkLost(error.to_string())
}

/// `None` for a value that was not given, an error when the connection cannot be trusted any more.
fn unless_uncertain<T>(value: Result<T, ElmError>) -> Result<Option<T>, LinkLost> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_fatal() => Err(lost(error)),
        Err(_) => Ok(None),
    }
}

/// A refusal is a definite answer. Anything else leaves open whether the unit did it.
fn answered(reply: Result<(), ElmError>) -> Result<WriteAnswer, LinkLost> {
    match reply {
        Ok(()) => Ok(WriteAnswer::Accepted),
        Err(ElmError::Negative(code)) => Ok(WriteAnswer::Refused { code }),
        Err(error) => Err(lost(error)),
    }
}

impl Unit for ModuleUnit<'_> {
    fn identify(&mut self) -> Result<UnitId, LinkLost> {
        let mut answers = BTreeMap::new();
        for zone in [VARIANT_IDENTIFIER, SERIAL_NUMBER] {
            if let ZoneRead::Bytes(bytes) = self.read(zone)? {
                answers.insert(zone, bytes);
            }
        }
        Ok(UnitId {
            profile: self.profile.to_owned(),
            module: self.module.name.clone(),
            answers,
        })
    }

    fn zones(&self) -> Vec<ZoneId> {
        self.zones.clone()
    }

    fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost> {
        let unread = match self.session.read(zone).data {
            Ok(bytes) => return Ok(ZoneRead::Bytes(bytes)),
            Err(unread) => unread,
        };
        match unread.error {
            Some(ElmError::NoData) => Ok(ZoneRead::Silent),
            Some(ElmError::Negative(code)) if !NOT_NOW.contains(&code) => {
                Ok(ZoneRead::NotAvailable { code })
            }
            _ => Err(LinkLost(format!("zone {zone:04X}: {}", unread.reason))),
        }
    }

    fn faults(&mut self) -> Result<FaultRead, LinkLost> {
        let message = match self.session.request(&Request::module_codes()).1 {
            Ok(message) => message,
            Err(unread) => {
                return match unread.error {
                    Some(ElmError::Negative(code)) if !NOT_NOW.contains(&code) => {
                        Ok(FaultRead::NotAvailable)
                    }
                    _ => Err(LinkLost(format!("fault codes: {}", unread.reason))),
                };
            }
        };
        let (reported, codes) = decode_module_codes(&message).map_err(lost)?;
        if reported & FAULT_MASK != FAULT_MASK {
            return Ok(FaultRead::NotAvailable);
        }
        let there = codes.iter().filter(|code| code.active || code.stored);
        Ok(FaultRead::Codes(
            there.map(|c| FaultCode(c.bytes)).collect(),
        ))
    }

    fn conditions(&mut self) -> Result<Conditions, LinkLost> {
        let volts = unless_uncertain(self.session.voltage())?;
        let speed = self.engine_value(VEHICLE_SPEED)?;
        let revolutions = self.engine_value(ENGINE_SPEED)?;
        Ok(Conditions {
            millivolts: volts.map(|volts| (volts * 1000.0).round() as u32),
            speed_kmh: speed.and_then(|data| match data[..] {
                [speed] => Some(u16::from(speed)),
                _ => None,
            }),
            engine_rpm: revolutions.and_then(|data| match data[..] {
                // quarters of a turn; the smallest movement counts
                [high, low] => Some(u16::from_be_bytes([high, low]).div_ceil(4)),
                _ => None,
            }),
        })
    }
}

impl WritableUnit for ModuleUnit<'_> {
    fn unlock(&mut self) -> Result<WriteAnswer, LinkLost> {
        answered(self.session.unlock(self.coding_key))
    }

    fn write(&mut self, zone: ZoneId, bytes: &[u8]) -> Result<WriteAnswer, LinkLost> {
        let value = ChangeRequest::write(zone, bytes).map_err(lost)?;
        answered(self.session.write(&value))
    }
}
