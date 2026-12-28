//! A control unit and a store in memory. Each counts its calls and can fail at one of them.

use crate::change::*;
use crate::common::ZoneId;
use crate::knowledge::{Choice, Field};
use crate::store::*;
use std::collections::{BTreeMap, BTreeSet};

pub const LIGHTS: ZoneId = 0x2100;
pub const WINDOWS: ZoneId = 0x2101;
pub const CLOCK: ZoneId = 0x2200;
pub const AIRBAG: ZoneId = 0x2300;
pub const ABSENT: ZoneId = 0x2400;
pub const VIN: ZoneId = 0xF190;
pub const SERIAL: ZoneId = 0xF18C;
pub const VERSION: ZoneId = 0xF080;

pub const LIGHTS_OFF: [u8; 2] = [0x8F, 0x01];
pub const LIGHTS_ON: [u8; 2] = [0x9F, 0x01];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// The request never arrived.
    Before,
    /// The connection broke halfway: a write leaves something that is neither old nor new.
    During,
    /// The unit did it, the answer was lost.
    After,
    /// The program was killed right before or right after the step.
    KilledBefore,
    KilledAfter,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnWrite {
    Store,
    Ignore,
    StoreOther,
    AlsoChange(ZoneId),
    /// The value goes into another zone.
    Miss(ZoneId),
    /// Another zone does not answer any more.
    Silence(ZoneId),
    Disappear,
    Refuse,
    RefuseButStore,
    StoreWithFault,
}

pub const OLD_FAULT: FaultCode = FaultCode([0x01, 0x71, 0x00]);
pub const NEW_FAULT: FaultCode = FaultCode([0x90, 0x03, 0x00]);

/// A whole list of codes.
pub fn codes(codes: &[FaultCode]) -> FaultList {
    FaultList {
        codes: codes.iter().copied().collect(),
        ..FaultList::default()
    }
}

pub struct FakeUnit {
    pub id: UnitId,
    pub zones: BTreeMap<ZoneId, ZoneRead>,
    pub faults: FaultList,
    pub conditions: Vec<Conditions>,
    pub ticking: BTreeSet<ZoneId>,
    pub on_write: OnWrite,
    pub unlock: WriteAnswer,
    pub calls: Vec<String>,
    pub fail_at: Option<(usize, When)>,
    asked: usize,
    lost: bool,
}

pub fn good_conditions() -> Conditions {
    Conditions {
        millivolts: Some(12_600),
        speed_kmh: Some(0),
        engine_rpm: Some(0),
    }
}

impl FakeUnit {
    pub fn new() -> Self {
        let bytes = |b: &[u8]| ZoneRead::Bytes(b.to_vec());
        Self {
            id: UnitId {
                profile: "psa".into(),
                module: "body".into(),
                answers: BTreeMap::from([
                    (SERIAL, b"SERIAL-A".to_vec()),
                    (VERSION, vec![0x00, 0x0D, 0x28, 0x53]),
                ]),
            },
            zones: BTreeMap::from([
                (LIGHTS, bytes(&LIGHTS_OFF)),
                (WINDOWS, bytes(&[0x00, 0x22])),
                (CLOCK, bytes(&[0x00, 0x10])),
                (AIRBAG, bytes(&[0x01])),
                (ABSENT, ZoneRead::NotAvailable { code: 0x31 }),
                (VIN, bytes(b"SECRETVIN")),
            ]),
            faults: codes(&[OLD_FAULT]),
            conditions: vec![good_conditions()],
            ticking: BTreeSet::new(),
            on_write: OnWrite::Store,
            unlock: WriteAnswer::Accepted,
            calls: vec![],
            fail_at: None,
            asked: 0,
            lost: false,
        }
    }

    pub fn set(&mut self, zone: ZoneId, bytes: &[u8]) {
        self.zones.insert(zone, ZoneRead::Bytes(bytes.to_vec()));
    }

    pub fn holds(&self, zone: ZoneId, bytes: &[u8]) -> bool {
        self.zones[&zone] == ZoneRead::Bytes(bytes.to_vec())
    }

    pub fn writes(&self) -> usize {
        self.calls
            .iter()
            .filter(|call| call.starts_with("write"))
            .count()
    }

    /// A new connection to the same unit.
    pub fn reconnect(&mut self) {
        self.calls.clear();
        self.fail_at = None;
        self.lost = false;
        self.asked = 0;
    }

    /// Runs one step, or breaks at it.
    fn step<T>(&mut self, name: String, act: impl FnOnce(&mut Self) -> T) -> Result<T, LinkLost> {
        assert!(!self.lost, "{name} was sent on a lost connection");
        self.calls.push(name.clone());
        let Some((_, when)) = self
            .fail_at
            .filter(|(index, _)| index + 1 == self.calls.len())
        else {
            return Ok(act(self));
        };
        self.lost = true;
        match when {
            When::Before => {}
            When::KilledBefore => panic!("killed before {name}"),
            When::During => {
                if name.starts_with("write") {
                    self.set(LIGHTS, &[0xEE, 0xEE]);
                }
            }
            When::After => {
                act(self);
            }
            When::KilledAfter => {
                act(self);
                panic!("killed after {name}");
            }
        }
        Err(LinkLost(format!("no answer to {name}")))
    }
}

impl Unit for FakeUnit {
    fn identify(&mut self) -> Result<UnitId, LinkLost> {
        self.step("identify".into(), |unit| unit.id.clone())
    }

    fn zones(&self) -> Vec<ZoneId> {
        self.zones.keys().copied().collect()
    }

    fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost> {
        self.step(format!("read {zone:04X}"), |unit| {
            if unit.ticking.contains(&zone)
                && let Some(ZoneRead::Bytes(bytes)) = unit.zones.get_mut(&zone)
                && let Some(last) = bytes.last_mut()
            {
                *last = last.wrapping_add(1);
            }
            unit.zones[&zone].clone()
        })
    }

    fn faults(&mut self) -> FaultList {
        let list = self.step("faults".into(), |unit| unit.faults.clone());
        list.unwrap_or_else(|lost| FaultList {
            lost: Some(lost),
            ..FaultList::default()
        })
    }

    fn conditions(&mut self) -> Result<Conditions, LinkLost> {
        self.step("conditions".into(), |unit| {
            let now = unit.conditions[unit.asked.min(unit.conditions.len() - 1)];
            unit.asked += 1;
            now
        })
    }
}

impl WritableUnit for FakeUnit {
    fn unlock(&mut self) -> Result<WriteAnswer, LinkLost> {
        self.step("unlock".into(), |unit| unit.unlock)
    }

    fn write(&mut self, zone: ZoneId, bytes: &[u8]) -> Result<WriteAnswer, LinkLost> {
        self.step(format!("write {zone:04X}"), |unit| {
            match unit.on_write {
                OnWrite::Store | OnWrite::RefuseButStore => unit.set(zone, bytes),
                OnWrite::StoreWithFault => {
                    unit.set(zone, bytes);
                    unit.faults = codes(&[OLD_FAULT, NEW_FAULT]);
                }
                OnWrite::Ignore | OnWrite::Refuse => {}
                OnWrite::StoreOther => unit.set(zone, &[0x00, 0x00]),
                OnWrite::AlsoChange(other) => {
                    unit.set(zone, bytes);
                    unit.set(other, &[0x77, 0x77]);
                }
                OnWrite::Miss(other) => unit.set(other, bytes),
                OnWrite::Silence(other) => {
                    unit.set(zone, bytes);
                    unit.zones.insert(other, ZoneRead::Silent);
                }
                OnWrite::Disappear => {
                    unit.zones
                        .insert(zone, ZoneRead::NotAvailable { code: 0x22 });
                }
            }
            match unit.on_write {
                OnWrite::Refuse | OnWrite::RefuseButStore => WriteAnswer::Refused { code: 0x33 },
                _ => WriteAnswer::Accepted,
            }
        })
    }
}

#[derive(Default)]
pub struct FakeVault {
    pub snapshots: BTreeMap<String, Snapshot>,
    pub first: Option<String>,
    pub journal: Vec<(Plan, ChangeState)>,
    /// Step name, which occurrence (from 0), and whether the step still took effect.
    pub fail: Option<(&'static str, usize, bool)>,
    /// The saved copy comes back altered.
    pub spoils: bool,
    pub seen: std::cell::Cell<usize>,
}

impl FakeVault {
    /// `Some(true)`: fail, but the data is on disk all the same.
    fn failure(&self, step: &str) -> Option<bool> {
        let (name, nth, took_effect) = self.fail?;
        if name != step {
            return None;
        }
        self.seen.set(self.seen.get() + 1);
        (self.seen.get() == nth + 1).then_some(took_effect)
    }

    fn check(&self, step: &str) -> Result<(), VaultError> {
        match self.failure(step) {
            None => Ok(()),
            Some(_) => Err(VaultError(format!("{step} failed"))),
        }
    }

    pub fn works_again(&mut self) {
        self.fail = None;
        self.seen.set(0);
    }

    pub fn last_state(&self) -> Option<ChangeState> {
        self.journal.last().map(|(_, state)| *state)
    }

    fn write(&mut self, step: &str, act: impl FnOnce(&mut Self)) -> Result<(), VaultError> {
        let failure = self.failure(step);
        if failure != Some(false) {
            act(self);
        }
        match failure {
            None => Ok(()),
            Some(_) => Err(VaultError(format!("{step} failed"))),
        }
    }
}

impl Vault for FakeVault {
    fn save_snapshot(&mut self, name: &str, snapshot: &Snapshot) -> Result<(), VaultError> {
        if self.snapshots.contains_key(name) {
            return Err(VaultError(format!("snapshot {name} exists")));
        }
        let mut kept = snapshot.clone();
        if self.spoils {
            kept.zones.remove(&WINDOWS);
        }
        self.write("save", |vault| {
            vault.first.get_or_insert_with(|| name.to_owned());
            vault.snapshots.insert(name.to_owned(), kept);
        })
    }

    fn load_snapshot(&self, name: &str, _simulated: bool) -> Result<Snapshot, VaultError> {
        self.check("load")?;
        self.snapshots
            .get(name)
            .cloned()
            .ok_or_else(|| VaultError(format!("snapshot {name} is missing or damaged")))
    }

    fn snapshot_lost(&self, name: &str) -> Result<bool, VaultError> {
        self.check("lost")?;
        Ok(!self.snapshots.contains_key(name))
    }

    fn original(&self, _unit: &UnitId, _simulated: bool) -> Result<Option<String>, VaultError> {
        self.check("original")?;
        Ok(self.first.clone())
    }

    fn open_change(&self) -> Result<Option<Plan>, VaultError> {
        self.check("open")?;
        Ok(self
            .journal
            .iter()
            .find(|(_, state)| matches!(state, ChangeState::Intended | ChangeState::Unknown))
            .map(|(plan, _)| plan.clone()))
    }

    fn begin(&mut self, change: &Plan) -> Result<(), VaultError> {
        let entry = (change.clone(), ChangeState::Intended);
        self.write("begin", |vault| vault.journal.push(entry))
    }

    fn mark(&mut self, state: ChangeState) -> Result<(), VaultError> {
        self.write("mark", |vault| vault.journal.last_mut().unwrap().1 = state)
    }

    fn last_verified(&self, unit: &UnitId, _simulated: bool) -> Result<Option<Plan>, VaultError> {
        self.check("last")?;
        Ok(self
            .journal
            .iter()
            .rev()
            .find(|(plan, state)| *state == ChangeState::Verified && plan.unit == *unit)
            .map(|(plan, _)| plan.clone()))
    }
}

fn field(zone: ZoneId, name: &str, zone_length: usize, mask: u64, on: u64) -> Field {
    let choice = |name: &str, bits| Choice {
        name: name.into(),
        bits,
    };
    Field {
        zone,
        name: name.into(),
        zone_length,
        first: 0,
        width: 1,
        mask,
        choices: vec![choice("off", 0), choice("on", on)],
    }
}

/// The kind of the fake unit: its version answer holds the supplier in bytes 0-1 and the software in bytes 2-3.
pub fn kind() -> Kind {
    let mark = |first, any_of: &[[u8; 2]]| Mark {
        answer: VERSION,
        first,
        any_of: any_of.iter().map(|bytes| bytes.to_vec()).collect(),
    };
    Kind {
        profile: "psa".into(),
        module: "body".into(),
        variant: "Evo".into(),
        marks: vec![
            mark(0, &[[0x00, 0x0D]]),
            mark(2, &[[0x31, 0x13], [0x28, 0x53]]),
        ],
        serial: SERIAL,
    }
}

pub fn rules() -> Rules {
    Rules {
        kind: kind(),
        fields: vec![
            field(LIGHTS, "welcome light", 2, 0x30, 0x10),
            field(WINDOWS, "remote windows", 2, 0x01, 0x01),
            field(CLOCK, "clock", 2, 0x01, 0x01),
            field(AIRBAG, "airbag", 1, 0x01, 0x01),
            field(ABSENT, "absent", 2, 0x01, 0x01),
            field(VIN, "vin", 9, 0x01, 0x01),
        ],
        writable: BTreeSet::from([LIGHTS, WINDOWS, ABSENT]),
        denied: BTreeSet::from([AIRBAG]),
        identity: BTreeSet::from([VIN]),
        volatile: BTreeSet::from([CLOCK]),
        encode: rules::encode,
        decode: rules::decode,
    }
}

pub fn at(now: u64, snapshot_name: &str) -> Context {
    Context {
        now,
        snapshot_name: snapshot_name.into(),
        tool_version: "0.0.1".into(),
        simulated: true,
    }
}

pub fn change(zone: ZoneId, field: &str, choice: &str) -> Change {
    Change {
        zone,
        field: field.into(),
        choice: choice.into(),
    }
}

pub fn lights_on() -> Change {
    change(LIGHTS, "welcome light", "on")
}

/// The error of something that must not succeed. Plans and snapshots cannot be printed, so `unwrap_err` does not work.
pub fn error<T, E>(result: Result<T, E>) -> E {
    match result {
        Ok(_) => panic!("this was allowed"),
        Err(error) => error,
    }
}

/// A unit, a store and a good plan to switch the light on, made at 1000.
pub fn planned() -> (FakeUnit, FakeVault, Plan, String) {
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    let plan = plan(
        &mut unit,
        &mut vault,
        &rules(),
        &at(1000, "s1"),
        &lights_on(),
    )
    .unwrap();
    unit.reconnect();
    let typed = phrase(&plan);
    (unit, vault, plan, typed)
}
