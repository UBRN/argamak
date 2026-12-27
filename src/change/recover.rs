//! Settles a change that was left open: by reading the unit, or, when that can prove nothing any more, by a person's word.

use super::apply::{compare_rest, read_back, record};
use super::snapshot::{identify, load, same_unit};
use super::{Context, Failure, Outcome, Refusal, Rules, Sent, Unit, Vault};
use crate::common::ZoneId;
use crate::store::ChangeState;
use std::collections::BTreeSet;

/// Settles the open change by reading only. `Ok(None)`: nothing was open. `Ok(Some)`: the unit holds the old or the new
/// value and the change is closed. An error leaves it open. `accepted` are the other zones that an outcome named and that a
/// person accepts as they are now. Without a usable snapshot the outcome still says what the changed zone holds, but the
/// change stays open.
pub fn recover(
    unit: &mut dyn Unit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
    accepted: &BTreeSet<ZoneId>,
) -> Result<Option<Outcome>, Failure> {
    let unsettled = Failure::Unsettled;
    let open = vault
        .open_change()
        .map_err(|error| unsettled(error.into()))?;
    let Some(open) = open else {
        return Ok(None);
    };
    if open.simulated != context.simulated {
        return Err(unsettled(Refusal::OtherSource));
    }
    // A snapshot that cannot be loaded does not stop here: the journal entry itself holds the old and the new bytes, so the
    // unit can still be asked which of them it holds.
    let before = match load(vault, &open.snapshot, &open.unit, context.simulated) {
        Ok(before) => Ok(before),
        Err(Refusal::Vault(error)) => Err(error),
        Err(other) => return Err(unsettled(other)),
    };
    identify(unit, rules)
        .and_then(|id| same_unit(&open.unit, &id))
        .map_err(unsettled)?;
    let mut outcome = Outcome::new(&open, Sent::Earlier);
    let read = read_back(unit, &open, &mut outcome);
    let read = match &before {
        Ok(before) => read.and_then(|()| compare_rest(unit, before, rules, accepted, &mut outcome)),
        Err(_) => read,
    };
    outcome.lost = read.err();
    outcome.no_snapshot = before.err();
    let settled = [ChangeState::Verified, ChangeState::NotChanged];
    record(vault, outcome, &settled).map(Some)
}

/// What a person must type to have the open change looked at. The zones that may differ are part of it.
pub fn recovery_phrase(zone: ZoneId, accepted: &BTreeSet<ZoneId>) -> String {
    let zones: Vec<String> = accepted.iter().map(|zone| format!("{zone:04X}")).collect();
    match zones.is_empty() {
        true => format!("recover zone {zone:04X}"),
        false => format!("recover zone {zone:04X} and accept {}", zones.join(" ")),
    }
}

/// What a person must type to close the lines of the journal that cannot be read.
pub const DISMISS_PHRASE: &str = "close the damaged lines as unknown";

/// What a person must type to close the open change without proof.
pub fn closing_phrase(zone: ZoneId) -> String {
    format!("close zone {zone:04X} as unknown")
}

/// Closes the open change without proof. This is only for a change whose snapshot is lost for good, which would otherwise
/// block every later change. It is recorded as closed and unknown, never as verified, so undo does not use it.
/// The caller makes sure that `typed` comes from a person at a terminal.
pub fn close_unknown(vault: &mut dyn Vault, typed: &str) -> Result<(), Refusal> {
    let open = vault.open_change()?.ok_or(Refusal::NothingOpen)?;
    if !vault.snapshot_lost(&open.snapshot)? {
        return Err(Refusal::SnapshotNotLost(open.snapshot));
    }
    let phrase = closing_phrase(open.zone);
    if typed.trim() != phrase {
        return Err(Refusal::Phrase(phrase));
    }
    Ok(vault.mark(ChangeState::ClosedUnknown)?)
}
