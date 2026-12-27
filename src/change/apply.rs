//! Applies a plan with at most one write, and reads back what the unit holds after it.

use super::plan::{check_plan, phrase, refuse_open};
use super::snapshot::{Difference, bytes, compare, identify, keep, same_unit, take};
use super::{
    Conditions, Context, Failure, FaultList, Holds, LinkLost, Outcome, Refusal, Rules, Sent, Unit,
    Vault, WritableUnit, WriteAnswer,
};
use crate::common::ZoneId;
use crate::store::{ChangeState, Plan, Snapshot, ZoneRead};
use std::collections::BTreeSet;

/// Supply voltage allowed for a change. A 12 V unit is built to work from about 9 to 16 V. The lower limit keeps 3 V in
/// hand: a lead-acid battery at rest below 12.0 V is nearly empty and may drop out while the unit stores the value. The
/// upper limit is just above what a healthy charger gives (about 14.8 V).
const MILLIVOLTS: std::ops::RangeInclusive<u32> = 12_000..=15_000;

/// Largest spread between the readings. Cheap adapters measure in steps of 0.1 V and a fan or lamp moves the voltage by about
/// as much; more than 0.3 V means that something is loading the battery or that a contact is bad.
const MILLIVOLT_SPREAD: u32 = 300;

/// What a person gives for one plan of a restore.
pub struct Approval {
    pub typed: String,
    pub context: Context,
}

/// Applies one plan. `Ok` means verified and recorded; everything else is an error that says what is known.
/// The caller makes sure that `typed` comes from a person at a terminal.
pub fn apply(
    unit: &mut dyn WritableUnit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
    plan: &Plan,
    typed: &str,
) -> Result<Outcome, Failure> {
    let (before, faults) = prepare(unit, vault, rules, context, plan, typed)?;
    // From here on the journal points at the snapshot from right before the write, not at the older one of the plan.
    let entry = Plan {
        snapshot: context.snapshot_name.clone(),
        ..plan.clone()
    };
    vault.begin(&entry).map_err(Refusal::from)?;

    let (sent, link) = send(unit, plan);
    let mut outcome = Outcome::new(&entry, sent, faults);
    // After a lost connection nothing more is sent, not even a question.
    let read = link.and_then(|()| read_back(unit, &entry, &mut outcome));
    // Both readings used one list of zones, so a zone that only the second one has is a surprise.
    let zones = before.zones.keys().copied().chain(unit.zones()).collect();
    let nothing = BTreeSet::new();
    let read = read
        .and_then(|()| compare_rest(unit, &before, zones, rules, &nothing, &mut outcome))
        .and_then(|()| compare_faults(unit, &mut outcome));
    outcome.lost = read.err();
    record(vault, outcome, &[ChangeState::Verified])
}

/// Applies the plans of a restore in order, each with its own approval. It stops when `approve` gives nothing, at the
/// first plan that is not verified, and after one that brought a new fault code or whose codes are not known.
/// Only the last result can be an error.
pub fn apply_each(
    unit: &mut dyn WritableUnit,
    vault: &mut dyn Vault,
    rules: &Rules,
    plans: &[Plan],
    approve: &mut dyn FnMut(&Plan) -> Option<Approval>,
) -> Vec<Result<Outcome, Failure>> {
    let mut results = vec![];
    for plan in plans {
        let Some(approval) = approve(plan) else {
            break;
        };
        let context = &approval.context;
        results.push(apply(unit, vault, rules, context, plan, &approval.typed));
        let clean = |outcome: &Outcome| outcome.new_faults.as_ref().is_some_and(Vec::is_empty);
        if !results
            .last()
            .is_some_and(|last| last.as_ref().is_ok_and(clean))
        {
            break;
        }
    }
    results
}

/// Every check before the journal entry. Returns the state right before the write, saved, and the fault codes as they came.
fn prepare(
    unit: &mut dyn WritableUnit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
    plan: &Plan,
    typed: &str,
) -> Result<(Snapshot, FaultList), Refusal> {
    refuse_open(vault)?;
    let phrase = phrase(plan);
    if typed.trim() != phrase {
        return Err(Refusal::Phrase(phrase));
    }
    if !(plan.created_at..plan.expires_at).contains(&context.now) {
        return Err(Refusal::Expired);
    }
    check_plan(vault, rules, context, plan)?;

    let id = identify(unit, rules)?;
    same_unit(&plan.unit, &id)?;
    // The first voltage is read before the snapshot, the others after it: the time between them makes "stable" mean
    // something, and a flat battery is found before a long reading.
    let first = check_conditions(unit.conditions()?)?;
    let (before, faults) = take(unit, id, rules, context)?;
    if bytes(&before, plan.zone)? != plan.old {
        return Err(Refusal::ChangedSince(plan.zone));
    }
    keep(vault, &context.snapshot_name, &before)?;
    let second = check_conditions(unit.conditions()?)?;
    let third = check_conditions(unit.conditions()?)?;
    let (low, high) = (first.min(second).min(third), first.max(second).max(third));
    if high.abs_diff(low) > MILLIVOLT_SPREAD {
        return Err(Refusal::Conditions(format!(
            "the supply voltage is not stable, it moved between {low} and {high} mV"
        )));
    }
    Ok((before, faults))
}

/// Returns the supply voltage when everything else is as it must be. A value that cannot be read counts as not met.
fn check_conditions(now: Conditions) -> Result<u32, Refusal> {
    let not_met = |reason: &str| Err(Refusal::Conditions(reason.to_owned()));
    match now.speed_kmh {
        None => return not_met("the vehicle speed could not be read"),
        Some(0) => {}
        Some(_) => return not_met("the vehicle is moving"),
    }
    match now.engine_rpm {
        None => return not_met("the engine speed could not be read"),
        Some(0) => {}
        Some(_) => return not_met("the engine is running"),
    }
    match now.millivolts {
        None => not_met("the supply voltage could not be read"),
        Some(millivolts) if MILLIVOLTS.contains(&millivolts) => Ok(millivolts),
        Some(millivolts) => not_met(&format!(
            "the supply voltage is {millivolts} mV, needed is {} to {} mV",
            MILLIVOLTS.start(),
            MILLIVOLTS.end()
        )),
    }
}

/// Unlocks once and writes once. This is the only place that writes.
fn send(unit: &mut dyn WritableUnit, plan: &Plan) -> (Sent, Result<(), LinkLost>) {
    match unit.unlock() {
        Ok(WriteAnswer::Accepted) => {}
        Ok(WriteAnswer::Refused { code }) => return (Sent::UnlockRefused { code }, Ok(())),
        Err(lost) => return (Sent::UnlockUnanswered, Err(lost)),
    }
    match unit.write(plan.zone, &plan.new) {
        Ok(WriteAnswer::Accepted) => (Sent::Accepted, Ok(())),
        Ok(WriteAnswer::Refused { code }) => (Sent::Refused { code }, Ok(())),
        Err(lost) => (Sent::Unanswered, Err(lost)),
    }
}

/// Reads the changed zone. This comes before anything else, because it matters most if the connection breaks.
pub(super) fn read_back(
    unit: &mut dyn Unit,
    plan: &Plan,
    outcome: &mut Outcome,
) -> Result<(), LinkLost> {
    outcome.holds = match unit.read(plan.zone)? {
        ZoneRead::Bytes(bytes) if bytes == plan.old => Holds::Old,
        ZoneRead::Bytes(bytes) if bytes == plan.new => Holds::New,
        ZoneRead::Bytes(_) => Holds::Neither,
        ZoneRead::NotAvailable { .. } | ZoneRead::Silent => Holds::NotRead,
    };
    Ok(())
}

/// Compares `zones` except the changed one with the snapshot.
pub(super) fn compare_rest(
    unit: &mut dyn Unit,
    before: &Snapshot,
    mut zones: BTreeSet<ZoneId>,
    rules: &Rules,
    accepted: &BTreeSet<ZoneId>,
    outcome: &mut Outcome,
) -> Result<(), LinkLost> {
    zones.remove(&outcome.zone);
    for zone in zones {
        let now = unit.read(zone)?;
        let listed = rules.volatile.contains(&zone);
        match compare(before.zones.get(&zone), Some(&now), listed) {
            Difference::None => {}
            Difference::Expected => outcome.volatile.push(zone),
            Difference::Unexpected if accepted.contains(&zone) => outcome.accepted.push(zone),
            Difference::Unexpected => outcome.changed.push(zone),
        }
    }
    Ok(())
}

/// Reads the fault codes and compares them with those from before.
pub(super) fn compare_faults(unit: &mut dyn Unit, outcome: &mut Outcome) -> Result<(), LinkLost> {
    let now = unit.faults();
    outcome.compare_faults(&now);
    now.lost.map_or(Ok(()), Err)
}

/// Puts the state in the journal. Only a wanted state that is safely recorded is a success.
pub(super) fn record(
    vault: &mut dyn Vault,
    mut outcome: Outcome,
    wanted: &[ChangeState],
) -> Result<Outcome, Failure> {
    let state = outcome.state();
    outcome.unrecorded = vault.mark(state).err();
    // A mark that failed may still have reached one of the two copies, and then it counts.
    outcome.in_one_copy = outcome.unrecorded.is_some() && matches!(vault.open_change(), Ok(None));
    if outcome.unrecorded.is_none() && wanted.contains(&state) {
        Ok(outcome)
    } else {
        Err(Failure::Ended(Box::new(outcome)))
    }
}
