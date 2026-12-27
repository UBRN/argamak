//! Settling what an earlier run left open: a change whose end was never recorded, or a line of the
//! journal that was cut off. Nothing here writes to a unit.

use super::view::{OpenChange, Recovered};
use super::workshop::{Workshop, finished, text};
use super::{DISMISS_PHRASE, Failure, Refusal, Vault, close_unknown, recover, recovery_phrase};
use crate::common::ZoneId;
use std::collections::BTreeSet;

impl Workshop {
    /// The change that was started and never settled.
    pub fn open_change(&self) -> Result<Option<OpenChange>, String> {
        // A damaged line has a step of its own, and is no reason to hide the change before it.
        match self.disk.open_change() {
            Ok(open) => Ok(open.as_ref().map(OpenChange::new)),
            Err(_) if self.damaged_lines()? > 0 => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Finds out which value the unit holds, by reading only, and settles the open change. The other
    /// zones in `accepted` may differ: a person looked at them.
    pub fn recover(
        &mut self,
        accepted: &BTreeSet<ZoneId>,
        typed: &str,
    ) -> Result<Recovered, String> {
        let open = self.disk.open_change().map_err(text)?;
        let open = open.ok_or_else(|| Refusal::NothingOpen.to_string())?;
        let phrase = recovery_phrase(open.zone, accepted);
        if typed.trim() != phrase {
            return Err(Refusal::Phrase(phrase).to_string());
        }
        let unit = (open.unit.profile.as_str(), open.unit.module.as_str());
        let (settled, mut notes) = self.at_unit(unit, |bench| {
            let context = bench.context()?;
            let unit = &mut bench.unit;
            Ok::<_, String>(recover(unit, bench.disk, &bench.rules, &context, accepted))
        })?;
        let settled =
            settled?.and_then(|outcome| outcome.ok_or(Failure::Unsettled(Refusal::NothingOpen)));
        notes.extend(self.log("recover", &open, &settled));
        let applied = finished("", &open, settled, notes)?;
        Ok(Recovered {
            source: applied.source,
            module: applied.module,
            zone: applied.zone,
            state: applied.state,
            text: applied.text,
            notes: applied.notes,
        })
    }

    /// Whether the open change can never be proven, because every copy of its snapshot is lost.
    pub fn is_unprovable(&self) -> Result<bool, String> {
        match self.disk.open_change().map_err(text)? {
            Some(open) => self.disk.snapshot_lost(&open.snapshot).map_err(text),
            None => Ok(false),
        }
    }

    /// Closes such a change without proof, on the word of a person.
    pub fn close_unknown(&mut self, typed: &str) -> Result<(), String> {
        close_unknown(&mut self.disk, typed).map_err(text)
    }

    pub fn damaged_lines(&self) -> Result<usize, String> {
        self.disk.damaged_lines().map_err(text)
    }

    /// Closes the lines of the journal that cannot be read, on the word of a person.
    pub fn dismiss_damaged(&mut self, typed: &str) -> Result<(), String> {
        if typed.trim() != DISMISS_PHRASE {
            return Err(Refusal::Phrase(DISMISS_PHRASE.into()).to_string());
        }
        self.disk.dismiss_damaged().map_err(text)
    }
}
