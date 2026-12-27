//! Settling what an earlier run left open: a change whose end was never recorded, or a line of the
//! journal that was cut off. Nothing here writes to a unit.

use super::view::{self, OpenChange, Recovered};
use super::workshop::{STARTED, Workshop, finished, outcome_word, text, with_notes};
use super::{
    DISMISS_PHRASE, Failure, Refusal, Vault, close_unknown, needs_a_word, recover, recovery_phrase,
};
use crate::car::Memory;
use crate::common::ZoneId;
use crate::store::ChangeState;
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
        let early = self.log("recover", &open, STARTED);
        let worked = self.at_unit(unit, &Memory::default(), |bench| {
            let context = bench.context()?;
            let unit = &mut bench.unit;
            let settled = recover(unit, bench.disk, &bench.rules, &context, accepted);
            Ok(settled.and_then(|open| open.ok_or(Failure::Unsettled(Refusal::NothingOpen))))
        });
        let worked = worked.map_err(|reason| {
            let late = self.log("recover", &open, "not settled");
            with_notes(reason, [early.clone(), late].concat())
        })?;
        let (settled, mut notes) = worked.with_codes_told();
        notes.extend(early);
        notes.extend(self.log("recover", &open, outcome_word(&settled)));
        self.looked = match &settled {
            Err(Failure::Ended(outcome)) => Some((**outcome).clone()),
            _ => None,
        };
        let applied = finished("", &open, settled, notes)?;
        Ok(Recovered {
            source: applied.source,
            module: applied.module,
            zone: applied.zone,
            state: applied.state,
            text: applied.text,
            codes: applied.codes,
            notes: applied.notes,
        })
    }

    /// Whether `recover` looked at the open change and only the word of a person can close it.
    pub fn needs_a_word(&self) -> Result<bool, String> {
        match &self.looked {
            Some(looked) => needs_a_word(&self.disk, looked).map_err(text),
            None => Ok(false),
        }
    }

    /// Closes such a change without proof, on the word of a person. What `recover` found out about the fault
    /// codes stays part of the result.
    pub fn close_unknown(&mut self, typed: &str) -> Result<Recovered, String> {
        let open = self.disk.open_change().map_err(text)?;
        let (Some(open), Some(looked)) = (open, self.looked.clone()) else {
            return Err(Refusal::NotLookedAt.to_string());
        };
        close_unknown(&mut self.disk, &looked, typed).map_err(text)?;
        self.looked = None;
        let state = view::state_word(ChangeState::ClosedUnknown);
        let notes = self.log("close", &open, state);
        Ok(Recovered::closed(&open, &looked, state, notes))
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
