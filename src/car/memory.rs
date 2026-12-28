//! What one command has heard. A command may need several connections, and a unit, a code or a value that
//! came on one of them counts for the whole command.

use super::stray::Stray;
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Clone, Default)]
pub struct Heard {
    /// Every control unit that has sent anything, except to a request for it alone: such a module need not
    /// answer the whole car.
    pub units: BTreeSet<CanId>,
    /// Units with an address byte that were asked. They put the address of the tester in front of every frame.
    addressed: BTreeSet<CanId>,
    /// What was said and not taken as an answer.
    pub strays: Vec<Stray>,
    /// What a person has to know about the adapter.
    pub notes: Vec<String>,
    /// What each unit said that it offers, by the request for that list.
    offers: BTreeMap<(CanId, Vec<u8>), [u8; 4]>,
}

/// Every connection that was started with it writes down here what it hears, at once.
#[derive(Clone, Default)]
pub struct Memory(Arc<Mutex<Heard>>);

impl Memory {
    /// What came until now. A connection that is still open may have more to say.
    pub fn heard(&self) -> Heard {
        self.lock().clone()
    }

    /// The control units that were heard until now.
    pub fn units(&self) -> BTreeSet<CanId> {
        self.lock().units.clone()
    }

    pub(super) fn addressed(&self) -> BTreeSet<CanId> {
        self.lock().addressed.clone()
    }

    pub(super) fn add_addressed(&self, unit: CanId) {
        self.lock().addressed.insert(unit);
    }

    /// The last list that this unit gave to such a request, on whatever connection.
    pub(super) fn offered(&self, unit: CanId, list: &[u8]) -> Option<[u8; 4]> {
        self.lock().offers.get(&(unit, list.to_vec())).copied()
    }

    pub(super) fn add_offer(&self, unit: CanId, list: &[u8], bits: [u8; 4]) {
        self.lock().offers.insert((unit, list.to_vec()), bits);
    }

    fn lock(&self) -> MutexGuard<'_, Heard> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn add_unit(&self, unit: CanId) {
        self.lock().units.insert(unit);
    }

    pub(super) fn add_stray(&self, stray: Stray) {
        self.lock().strays.push(stray);
    }

    pub(super) fn add_note(&self, note: String) {
        let mut heard = self.lock();
        if !heard.notes.contains(&note) {
            heard.notes.push(note);
        }
    }
}
