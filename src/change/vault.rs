//! What a change needs from the store, and the store on disk that gives it.

use crate::store::{
    Attempt, ChangeState, Entry, EntryId, Listed, Plan, Snapshot, Store, StoreError, UnitId,
};
use std::cell::RefCell;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VaultError(pub String);

/// What the engine needs from the store. A change is open while its state is `Intended` or `Unknown`.
/// The engine itself checks that a loaded snapshot belongs to the right unit and source.
/// `simulated` is true when the simulator is meant, false for a vehicle.
pub trait Vault {
    /// Keeps a new snapshot. An existing name is an error. Returns after the data is safe on disk.
    fn save_snapshot(&mut self, name: &str, snapshot: &Snapshot) -> Result<(), VaultError>;
    /// A missing or damaged snapshot is an error.
    fn load_snapshot(&self, name: &str, simulated: bool) -> Result<Snapshot, VaultError>;
    /// True only when it is certain that no copy can be used again: each one is missing or damaged. A copy that merely
    /// cannot be reached now is an error.
    fn snapshot_lost(&self, name: &str) -> Result<bool, VaultError>;
    /// Name of the snapshot that shows this unit as it was before its first change. `None` when there is none.
    fn original(&self, unit: &UnitId, simulated: bool) -> Result<Option<String>, VaultError>;
    /// The open change of any unit. A journal or an entry that cannot be read is an error, not `None`.
    fn open_change(&self) -> Result<Option<Plan>, VaultError>;
    /// Records the change as `Intended`. Returns after the entry is safe on disk.
    fn begin(&mut self, change: &Plan) -> Result<(), VaultError>;
    /// Sets the state of the open change. Returns after it is safe on disk.
    fn mark(&mut self, state: ChangeState) -> Result<(), VaultError>;
    /// The newest `Verified` change of this unit.
    fn last_verified(&self, unit: &UnitId, simulated: bool) -> Result<Option<Plan>, VaultError>;
}

/// The store on disk, as the engine needs it.
pub struct Disk {
    store: Store,
    notes: RefCell<Vec<String>>,
}

impl Disk {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            notes: RefCell::default(),
        }
    }

    /// Damaged snapshot copies met since the last call. Nothing failed, because the other copy was good, but the person
    /// has to be told that only one is left.
    pub fn take_notes(&self) -> Vec<String> {
        self.notes.take()
    }

    /// A name for a new snapshot that no other has.
    pub fn free_name(&self, wanted: &str) -> Result<String, VaultError> {
        self.store.free_name(wanted).map_err(failed)
    }

    pub fn snapshots(&self) -> Result<Vec<Listed>, VaultError> {
        self.store.list().map_err(failed)
    }

    /// The names of those that have no good copy left.
    pub fn damaged_snapshots(&self) -> Result<Vec<String>, VaultError> {
        self.store.damaged().map_err(failed)
    }

    /// Gives the name the plan was kept as.
    pub fn save_plan(&mut self, wanted: &str, plan: &Plan) -> Result<String, VaultError> {
        self.store.save_plan(wanted, plan).map_err(failed)
    }

    pub fn load_plan(&self, name: &str) -> Result<Plan, VaultError> {
        self.store.load_plan(name).map_err(failed)
    }

    /// Adds a line to the log of attempts.
    pub fn log(&mut self, attempt: &Attempt) -> Result<(), VaultError> {
        self.store.log(attempt).map_err(failed)
    }

    /// The newest verified change of any unit of this source.
    pub fn newest_verified(&self, simulated: bool) -> Result<Option<Plan>, VaultError> {
        self.newest(|plan| plan.simulated == simulated)
    }

    fn newest(&self, wanted: impl Fn(&Plan) -> bool) -> Result<Option<Plan>, VaultError> {
        let entries = self.store.entries().map_err(failed)?;
        Ok(entries.into_iter().rev().find_map(|entry| match entry {
            Entry::Change {
                state: ChangeState::Verified,
                plan,
                ..
            } if wanted(&plan) => Some(*plan),
            _ => None,
        }))
    }

    /// Lines of the journal that cannot be read, as after a power cut while one was written.
    pub fn damaged_lines(&self) -> Result<usize, VaultError> {
        Ok(self.damaged()?.len())
    }

    /// Closes the damaged lines. The change one of them may have been about is lost with it.
    pub fn dismiss_damaged(&mut self) -> Result<(), VaultError> {
        for id in self.damaged()? {
            let closed = self.store.mark(id, ChangeState::ClosedUnknown);
            closed.map_err(failed)?;
        }
        Ok(())
    }

    fn damaged(&self) -> Result<Vec<EntryId>, VaultError> {
        let open = self.store.open_entries().map_err(failed)?;
        let damaged = open.into_iter().filter_map(|entry| match entry {
            Entry::Damaged { id } => Some(id),
            Entry::Change { .. } => None,
        });
        Ok(damaged.collect())
    }

    fn open_entry(&self) -> Result<Option<(EntryId, Plan)>, VaultError> {
        match self.store.open_entries().map_err(failed)?.into_iter().next() {
            None => Ok(None),
            Some(Entry::Change { id, plan, .. }) => Ok(Some((id, *plan))),
            Some(Entry::Damaged { .. }) => Err(VaultError(
                "the journal has a line that cannot be read, so a change may be open that nobody can name; run recover"
                    .into(),
            )),
        }
    }
}

fn failed(error: StoreError) -> VaultError {
    VaultError(error.to_string())
}

impl Vault for Disk {
    fn save_snapshot(&mut self, name: &str, snapshot: &Snapshot) -> Result<(), VaultError> {
        self.store.save(name, snapshot).map(drop).map_err(failed)
    }

    fn load_snapshot(&self, name: &str, simulated: bool) -> Result<Snapshot, VaultError> {
        let loaded = self.store.load(name, simulated).map_err(failed)?;
        if let Some((side, fault)) = loaded.fault {
            let note =
                format!("the {side} copy of snapshot {name} is {fault}; the other one was used");
            self.notes.borrow_mut().push(note);
        }
        Ok(loaded.snapshot)
    }

    fn snapshot_lost(&self, name: &str) -> Result<bool, VaultError> {
        self.store.is_lost(name).map_err(failed)
    }

    fn original(&self, unit: &UnitId, simulated: bool) -> Result<Option<String>, VaultError> {
        match self.store.original(unit, simulated) {
            Ok(original) => Ok(original.map(|(name, _)| name)),
            Err(StoreError::ChangedBefore) => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    fn open_change(&self) -> Result<Option<Plan>, VaultError> {
        Ok(self.open_entry()?.map(|(_, plan)| plan))
    }

    fn begin(&mut self, change: &Plan) -> Result<(), VaultError> {
        self.store.begin(change).map(drop).map_err(failed)
    }

    fn mark(&mut self, state: ChangeState) -> Result<(), VaultError> {
        let (id, _) = self
            .open_entry()?
            .ok_or_else(|| VaultError("no change is open".into()))?;
        self.store.mark(id, state).map_err(failed)
    }

    fn last_verified(&self, unit: &UnitId, simulated: bool) -> Result<Option<Plan>, VaultError> {
        self.newest(|plan| plan.unit == *unit && plan.simulated == simulated)
    }
}
