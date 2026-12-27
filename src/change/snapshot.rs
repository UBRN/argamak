//! Reads, keeps and compares every zone of a unit.

use super::{Context, FaultList, LinkLost, Refusal, Rules, Unit, Vault};
use crate::common::ZoneId;
use crate::store::{Snapshot, UnitId, ZoneRead};
use std::collections::{BTreeMap, BTreeSet};

/// Asks the unit what it is, and stops when the rules are not for it.
pub(super) fn identify(unit: &mut dyn Unit, rules: &Rules) -> Result<UnitId, Refusal> {
    let id = unit.identify()?;
    rules.kind.check(&id)?;
    Ok(id)
}

pub(super) fn same_unit(expected: &UnitId, actual: &UnitId) -> Result<(), Refusal> {
    if (&expected.profile, &expected.module) != (&actual.profile, &actual.module) {
        return Err(Refusal::OtherModule);
    }
    if expected.answers != actual.answers {
        return Err(Refusal::OtherUnit);
    }
    Ok(())
}

/// Reads every zone twice: a single reading could hold a transmission error, and would then be written back by an undo.
/// The fault codes are only compared, never put back. A list that is not known to be whole is kept as none, so the list as
/// it came is given beside the snapshot.
pub(super) fn take(
    unit: &mut dyn Unit,
    id: UnitId,
    rules: &Rules,
    context: &Context,
) -> Result<(Snapshot, FaultList), Refusal> {
    let first = read_all(unit)?;
    let zones = read_all(unit)?;
    let all: BTreeSet<&ZoneId> = first.keys().chain(zones.keys()).collect();
    let unstable: Vec<ZoneId> = all
        .into_iter()
        .copied()
        .filter(|zone| {
            let listed = rules.volatile.contains(zone);
            compare(first.get(zone), zones.get(zone), listed) == Difference::Unexpected
        })
        .collect();
    if !unstable.is_empty() {
        return Err(Refusal::Unstable(unstable));
    }
    let faults = unit.faults();
    if let Some(lost) = faults.lost {
        return Err(lost.into());
    }
    let snapshot = Snapshot {
        tool_version: context.tool_version.clone(),
        taken_at: context.now,
        unit: id,
        simulated: context.simulated,
        zones,
        faults: faults.kept(),
    };
    Ok((snapshot, faults))
}

fn read_all(unit: &mut dyn Unit) -> Result<BTreeMap<ZoneId, ZoneRead>, LinkLost> {
    let zones = unit.zones();
    zones
        .into_iter()
        .map(|zone| Ok((zone, unit.read(zone)?)))
        .collect()
}

/// Saves a snapshot and proves that it can be read back.
pub(super) fn keep(vault: &mut dyn Vault, name: &str, snapshot: &Snapshot) -> Result<(), Refusal> {
    vault.save_snapshot(name, snapshot)?;
    if vault.load_snapshot(name, snapshot.simulated)? != *snapshot {
        return Err(Refusal::SnapshotNotKept);
    }
    Ok(())
}

/// Loads a snapshot that must belong to this unit and this source.
pub(super) fn load(
    vault: &dyn Vault,
    name: &str,
    unit: &UnitId,
    simulated: bool,
) -> Result<Snapshot, Refusal> {
    let snapshot = vault.load_snapshot(name, simulated)?;
    same_unit(unit, &snapshot.unit)?;
    if snapshot.simulated != simulated {
        return Err(Refusal::OtherSource);
    }
    Ok(snapshot)
}

pub(super) fn bytes(snapshot: &Snapshot, zone: ZoneId) -> Result<&[u8], Refusal> {
    match snapshot.zones.get(&zone) {
        Some(ZoneRead::Bytes(bytes)) => Ok(bytes),
        Some(ZoneRead::NotAvailable { .. } | ZoneRead::Silent) | None => Err(Refusal::NoZone(zone)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Difference {
    None,
    /// A listed zone has a new value, or gives another reason for having none.
    Expected,
    Unexpected,
}

/// A counter gets a new value. It does not get longer, and it does not appear or disappear.
pub(super) fn compare(
    before: Option<&ZoneRead>,
    now: Option<&ZoneRead>,
    listed: bool,
) -> Difference {
    match (before, now) {
        _ if before == now => Difference::None,
        (Some(ZoneRead::Bytes(before)), Some(ZoneRead::Bytes(now)))
            if listed && before.len() == now.len() =>
        {
            Difference::Expected
        }
        (Some(ZoneRead::NotAvailable { .. }), Some(ZoneRead::NotAvailable { .. })) if listed => {
            Difference::Expected
        }
        _ => Difference::Unexpected,
    }
}
