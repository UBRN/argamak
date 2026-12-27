//! Which control units a set of rules is for. The same zone number can mean something else in another kind of unit, even at
//! the same length, and a harmless value here can make that one unusable. So the kind is proven before anything else.

use super::Refusal;
use crate::common::ZoneId;
use crate::store::UnitId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    pub profile: String,
    pub module: String,
    /// Name for people, for example "NAC".
    pub variant: String,
    /// What the identification of this variant shows. All have to match. Without any, no unit matches.
    pub marks: Vec<Mark>,
    /// Identifier of the serial number, which tells two units of this kind apart.
    pub serial: ZoneId,
}

/// Bytes at a fixed place in one identification answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub answer: ZoneId,
    pub first: usize,
    /// One of these has to be there, for example one of the known software versions.
    pub any_of: Vec<Vec<u8>>,
}

impl Kind {
    pub(super) fn check(&self, unit: &UnitId) -> Result<(), Refusal> {
        if (&self.profile, &self.module) != (&unit.profile, &unit.module) {
            return Err(Refusal::OtherModule);
        }
        if unit
            .answers
            .get(&self.serial)
            .is_none_or(|serial| is_blank(serial))
        {
            return Err(Refusal::NoSerial);
        }
        if self.marks.is_empty() || !self.marks.iter().all(|mark| mark.is_on(unit)) {
            return Err(Refusal::OtherKind(self.variant.clone()));
        }
        Ok(())
    }
}

impl Mark {
    fn is_on(&self, unit: &UnitId) -> bool {
        let found = unit
            .answers
            .get(&self.answer)
            .and_then(|answer| answer.get(self.first..));
        // An empty mark would be on every unit.
        found.is_some_and(|found| {
            self.any_of
                .iter()
                .any(|wanted| !wanted.is_empty() && found.starts_with(wanted))
        })
    }
}

/// Empty, or only what memory holds that nobody ever wrote: many units would share such a number.
fn is_blank(serial: &[u8]) -> bool {
    serial.iter().all(|byte| matches!(byte, 0x00 | 0x20 | 0xFF))
}
