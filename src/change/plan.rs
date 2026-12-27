//! Makes plans: for one setting, for taking the last change back, and for putting zones back from a snapshot.
//! All of them, and the check of a plan before it is applied, go through `build`.

use super::snapshot::{Difference, bytes, compare, identify, keep, load, take};
use super::{Context, FaultList, PLAN_SECONDS, Refusal, Rules, Unit, Vault, WHOLE_ZONE};
use crate::common::{ZoneId, hex};
use crate::knowledge::Field;
use crate::store::{Plan, Snapshot};
use std::collections::BTreeSet;

/// What a person asks for. Only inside the engine may the field be `WHOLE_ZONE`; the choice is then the name of a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub zone: ZoneId,
    pub field: String,
    pub choice: String,
}

/// Every difference between the unit and a snapshot: with a plan, or with the reason why there is none.
pub struct Restore {
    /// Name of the snapshot to go back to.
    pub from: String,
    pub plans: Vec<Plan>,
    pub not_planned: Vec<(ZoneId, Refusal)>,
    /// The fault codes as they were then. Each step reads them anew.
    pub faults: FaultList,
}

/// What a person must type to apply this plan: the zone and the new value. Without spaces at the end, which a person
/// cannot see.
pub fn phrase(plan: &Plan) -> String {
    if plan.field == WHOLE_ZONE {
        return format!("change zone {:04X} to {}", plan.zone, hex(&plan.new));
    }
    format!(
        "change zone {:04X} {} to {}",
        plan.zone, plan.field, plan.new_choice
    )
    .trim_end()
    .to_owned()
}

/// Takes a snapshot and plans one change of one setting from it. Whole zones are only planned by `restore_plans` and `undo`.
pub fn plan(
    unit: &mut dyn Unit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
    change: &Change,
) -> Result<Plan, Refusal> {
    refuse_open(vault)?;
    if change.field == WHOLE_ZONE {
        return Err(Refusal::WholeZone);
    }
    check_zone(rules, change.zone)?;
    let id = identify(unit, rules)?;
    // The caller tells what is wrong with the list of fault codes: more of it can come until the unit is closed.
    let (now, _) = take(unit, id, rules, context)?;
    // Checked before it is saved: the first snapshot of a unit becomes the original, which must hold this zone.
    bytes(&now, change.zone)?;
    keep(vault, &context.snapshot_name, &now)?;
    build(vault, rules, change, &context.snapshot_name, &now)
}

/// Plans the way back from the last verified change of this unit.
pub fn undo(
    unit: &mut dyn Unit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
) -> Result<Plan, Refusal> {
    refuse_open(vault)?;
    let id = identify(unit, rules)?;
    let last = vault
        .last_verified(&id, context.simulated)?
        .ok_or(Refusal::NothingToUndo)?;
    load(vault, &last.snapshot, &id, context.simulated)?;
    let (now, _) = take(unit, id, rules, context)?;
    if bytes(&now, last.zone)? != last.new {
        return Err(Refusal::ChangedSince(last.zone));
    }
    keep(vault, &context.snapshot_name, &now)?;
    let choice = if last.field == WHOLE_ZONE {
        last.snapshot
    } else {
        last.old_choice
    };
    let change = Change {
        zone: last.zone,
        field: last.field,
        choice,
    };
    let plan = build(vault, rules, &change, &context.snapshot_name, &now)?;
    // Only possible when the definition of the setting changed in between.
    if plan.new != last.old {
        return Err(Refusal::AlteredPlan);
    }
    Ok(plan)
}

/// Compares the unit with a snapshot, by default the original one, and plans each zone that may be put back.
pub fn restore_plans(
    unit: &mut dyn Unit,
    vault: &mut dyn Vault,
    rules: &Rules,
    context: &Context,
    from: Option<&str>,
) -> Result<Restore, Refusal> {
    refuse_open(vault)?;
    let id = identify(unit, rules)?;
    // Asked before a snapshot is saved, or the one of today would become the original.
    let from = match from {
        Some(name) => name.to_owned(),
        None => vault
            .original(&id, context.simulated)?
            .ok_or(Refusal::NoOriginal)?,
    };
    let source = load(vault, &from, &id, context.simulated)?;
    let (now, faults) = take(unit, id, rules, context)?;
    keep(vault, &context.snapshot_name, &now)?;

    let mut restore = Restore {
        from,
        plans: vec![],
        not_planned: vec![],
        faults,
    };
    let zones: BTreeSet<&ZoneId> = source.zones.keys().chain(now.zones.keys()).collect();
    for &zone in zones {
        if compare(source.zones.get(&zone), now.zones.get(&zone), false) == Difference::None {
            continue;
        }
        let change = Change {
            zone,
            field: WHOLE_ZONE.to_owned(),
            choice: restore.from.clone(),
        };
        match build(vault, rules, &change, &context.snapshot_name, &now) {
            Ok(plan) => restore.plans.push(plan),
            // The store fails for every zone alike; that is not a property of this one.
            Err(Refusal::Vault(error)) => return Err(error.into()),
            Err(reason) => restore.not_planned.push((zone, reason)),
        }
    }
    Ok(restore)
}

pub(super) fn refuse_open(vault: &dyn Vault) -> Result<(), Refusal> {
    match vault.open_change()? {
        Some(open) => Err(Refusal::OpenChange(open.zone)),
        None => Ok(()),
    }
}

/// A plan comes from a file that anyone can edit, so it counts only if the same request gives the same plan again.
pub(super) fn check_plan(
    vault: &dyn Vault,
    rules: &Rules,
    context: &Context,
    plan: &Plan,
) -> Result<(), Refusal> {
    let before = load(vault, &plan.snapshot, &plan.unit, context.simulated)?;
    let change = Change {
        zone: plan.zone,
        field: plan.field.clone(),
        choice: plan.new_choice.clone(),
    };
    if build(vault, rules, &change, &plan.snapshot, &before)? != *plan {
        return Err(Refusal::AlteredPlan);
    }
    Ok(())
}

/// The plan that follows from a request, the rules and the snapshot `name`, and from nothing else.
fn build(
    vault: &dyn Vault,
    rules: &Rules,
    change: &Change,
    name: &str,
    before: &Snapshot,
) -> Result<Plan, Refusal> {
    let zone = change.zone;
    rules.kind.check(&before.unit)?;
    check_zone(rules, zone)?;
    let old = bytes(before, zone)?;
    let (old_choice, new) = if change.field == WHOLE_ZONE {
        // The settings of another layout mean nothing here, and a longer zone could not even be sent.
        let known = |field: &Field| field.zone == zone && field.zone_length == old.len();
        if !rules.fields.iter().any(known) {
            return Err(Refusal::OtherLayout(zone));
        }
        let source = load(vault, &change.choice, &before.unit, before.simulated)?;
        (name.to_owned(), bytes(&source, zone)?.to_vec())
    } else {
        set_field(rules, change, old)?
    };
    if new.len() != old.len() {
        return Err(Refusal::OtherLength(zone));
    }
    if new == old {
        return Err(Refusal::AlreadySet(zone));
    }
    Ok(Plan {
        unit: before.unit.clone(),
        simulated: before.simulated,
        zone,
        field: change.field.clone(),
        old_choice,
        new_choice: change.choice.clone(),
        old: old.to_vec(),
        new,
        snapshot: name.to_owned(),
        created_at: before.taken_at,
        expires_at: before.taken_at.saturating_add(PLAN_SECONDS),
    })
}

fn check_zone(rules: &Rules, zone: ZoneId) -> Result<(), Refusal> {
    if rules.denied.contains(&zone) {
        Err(Refusal::Denied(zone))
    } else if rules.identity.contains(&zone) {
        Err(Refusal::Identity(zone))
    } else if rules.volatile.contains(&zone) {
        Err(Refusal::Volatile(zone))
    } else if !rules.writable.contains(&zone) {
        Err(Refusal::NotWritable(zone))
    } else {
        Ok(())
    }
}

/// The present choice and the new bytes of the zone.
fn set_field(rules: &Rules, change: &Change, old: &[u8]) -> Result<(String, Vec<u8>), Refusal> {
    let zone = change.zone;
    let fields: Vec<&Field> = rules
        .fields
        .iter()
        .filter(|field| field.zone == zone && field.name == change.field)
        .collect();
    let [field] = fields[..] else {
        return Err(Refusal::FieldCount {
            zone,
            field: change.field.clone(),
            count: fields.len(),
        });
    };
    if old.len() != field.zone_length {
        return Err(Refusal::OtherLayout(zone));
    }
    let no_way_back = |reason: String| Refusal::PresentValue { zone, reason };
    let present = (rules.decode)(field, old).map_err(no_way_back)?;
    // Asked here, because an encoder may refuse a choice that the zone already holds.
    if present == change.choice {
        return Err(Refusal::AlreadySet(zone));
    }
    let new = (rules.encode)(field, old, &change.choice).map_err(Refusal::Encoding)?;
    if touches_more(field, old, &new) {
        return Err(Refusal::TouchesMore(zone));
    }
    if new.len() != old.len() {
        return Err(Refusal::OtherLength(zone));
    }
    // The way back is tried before the way there is offered.
    let back = (rules.encode)(field, &new, &present).map_err(no_way_back)?;
    if back != old {
        return Err(no_way_back("encoding it again gives other bytes".into()));
    }
    Ok((present, new))
}

/// Checked here and not left to the encoder: a wrong bit next to the field is a second change that nobody approved.
fn touches_more(field: &Field, old: &[u8], new: &[u8]) -> bool {
    let mask = field.mask.to_be_bytes();
    let allowed = |index: usize| {
        let offset = index.checked_sub(field.first)?;
        let from_end = field.width.checked_sub(offset)?.checked_sub(1)?;
        mask.iter().rev().nth(from_end)
    };
    old.iter()
        .zip(new)
        .enumerate()
        .any(|(index, (old, new))| (old ^ new) & !allowed(index).unwrap_or(&0) != 0)
}
