//! The engine, the real codec and the real store on disk together, on the fake unit. "A new start" always means that the
//! store was dropped and opened again, as after a crash.

use super::fake::*;
use crate::change::*;
use crate::store::*;
use std::collections::BTreeSet;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn start(&self) -> Disk {
        let path = self.0.path();
        match Store::open(&path.join("first"), &path.join("second")) {
            Ok(store) => Disk::new(store),
            Err(error) => panic!("{error}"),
        }
    }

    fn copies(&self, snapshot: &str) -> [PathBuf; 2] {
        ["first", "second"].map(|dir| self.0.path().join(dir).join(format!("{snapshot}.snapshot")))
    }

    fn lose(&self, snapshot: &str) {
        for copy in self.copies(snapshot) {
            fs::remove_file(copy).unwrap();
        }
    }
}

fn good<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{error}"),
    }
}

fn plan_lights(unit: &mut FakeUnit, disk: &mut Disk, now: u64, name: &str) -> Plan {
    good(plan(unit, disk, &rules(), &at(now, name), &lights_on()))
}

fn go(
    unit: &mut FakeUnit,
    disk: &mut Disk,
    now: u64,
    name: &str,
    plan: &Plan,
) -> Result<Outcome, Failure> {
    apply(unit, disk, &rules(), &at(now, name), plan, &phrase(plan))
}

fn settle(unit: &mut FakeUnit, disk: &mut Disk) -> Result<Option<Outcome>, Failure> {
    recover(unit, disk, &rules(), &at(2000, "unused"), &BTreeSet::new())
}

/// The value was stored, the answer to the write was lost, and the program was started again.
fn unanswered(place: &Place) -> (FakeUnit, Disk) {
    let mut unit = FakeUnit::new();
    let mut disk = place.start();
    let plan = plan_lights(&mut unit, &mut disk, 1000, "s1");
    unit.reconnect();
    unit.fail_at = Some((18, When::After));
    assert!(go(&mut unit, &mut disk, 1010, "s2", &plan).is_err());
    assert_eq!(unit.writes(), 1);
    unit.reconnect();
    drop(disk);
    (unit, place.start())
}

#[test]
fn plan_apply_undo_and_restore() {
    let place = Place::new();
    let mut unit = FakeUnit::new();
    let mut disk = place.start();
    let plan = plan_lights(&mut unit, &mut disk, 1000, "s1");
    assert_eq!(
        (plan.old_choice.as_str(), plan.new_choice.as_str()),
        ("off", "on")
    );
    assert!(plan.simulated);
    let outcome = good(go(&mut unit, &mut disk, 1010, "s2", &plan));
    assert_eq!(outcome.state(), ChangeState::Verified);
    assert!(unit.holds(LIGHTS, &LIGHTS_ON));
    drop(disk);

    let mut disk = place.start();
    let back = good(undo(&mut unit, &mut disk, &rules(), &at(1020, "s3")));
    assert_eq!(back.new, LIGHTS_OFF);
    good(go(&mut unit, &mut disk, 1030, "s4", &back));
    assert!(unit.holds(LIGHTS, &LIGHTS_OFF));

    // Something else changed two zones. The original snapshot brings both back, each with its own approval.
    unit.set(LIGHTS, &LIGHTS_ON);
    unit.set(WINDOWS, &[0x01, 0x22]);
    let context = at(1040, "s5");
    let restore = good(restore_plans(
        &mut unit,
        &mut disk,
        &rules(),
        &context,
        None,
    ));
    assert_eq!(restore.from, "s1");
    let mut number = 5;
    let results = apply_each(
        &mut unit,
        &mut disk,
        &rules(),
        &restore.plans,
        &mut |plan| {
            number += 1;
            Some(Approval {
                typed: phrase(plan),
                context: at(1050, &format!("s{number}")),
            })
        },
    );
    assert_eq!(results.len(), 2);
    results.into_iter().map(good).for_each(drop);
    assert!(unit.holds(LIGHTS, &LIGHTS_OFF) && unit.holds(WINDOWS, &[0x00, 0x22]));
    assert!(disk.take_notes().is_empty());
}

/// Breaks the connection or kills the program at one call, and starts again. Says whether the unit then
/// held the new value.
fn crash_and_go_on(index: usize, when: When) -> bool {
    let row = format!("call {index} {when:?}");
    let place = Place::new();
    let mut unit = FakeUnit::new();
    let mut disk = place.start();
    let plan = plan_lights(&mut unit, &mut disk, 1000, "s1");
    unit.reconnect();
    unit.fail_at = Some((index, when));
    let result = catch_unwind(AssertUnwindSafe(|| {
        go(&mut unit, &mut disk, 1010, "s2", &plan)
    }));
    assert!(!matches!(result, Ok(Ok(_))), "{row}");
    drop(disk);

    let mut disk = place.start();
    unit.reconnect();
    let outcome = good(settle(&mut unit, &mut disk));
    assert_eq!(outcome.is_some(), index >= 17, "{row}");
    assert_eq!(unit.writes(), 0, "{row}");
    assert!(good(disk.open_change()).is_none(), "{row}");
    let has_new = unit.holds(LIGHTS, &LIGHTS_ON);
    if let Some(outcome) = outcome {
        assert_eq!(outcome.holds == Holds::New, has_new, "{row}");
    }
    // The next step works from what the unit really holds.
    let next = if has_new {
        good(undo(&mut unit, &mut disk, &rules(), &at(2010, "s3")))
    } else {
        plan_lights(&mut unit, &mut disk, 2010, "s3")
    };
    good(go(&mut unit, &mut disk, 2020, "s4", &next));
    assert_eq!(unit.holds(LIGHTS, &LIGHTS_ON), !has_new, "{row}");
    has_new
}

#[test]
fn after_a_crash_anywhere_recover_tells_the_truth_and_work_can_go_on() {
    let ways = [
        When::Before,
        When::After,
        When::KilledBefore,
        When::KilledAfter,
    ];
    // Most of the time is spent waiting for the disk, so every call is tried side by side.
    let stored: usize = std::thread::scope(|all| {
        let calls: Vec<_> = (0..26)
            .map(|index| all.spawn(move || ways.map(|when| crash_and_go_on(index, when))))
            .collect();
        let held = calls.into_iter().flat_map(|call| call.join().unwrap());
        held.filter(|has_new| *has_new).count()
    });
    assert!(stored > 10, "{stored}");
}

#[test]
fn an_open_change_of_the_simulator_is_not_settled_as_one_of_a_vehicle() {
    let place = Place::new();
    let (mut unit, mut disk) = unanswered(&place);
    let vehicle = Context {
        simulated: false,
        ..at(2000, "unused")
    };
    // With the snapshot and without it.
    for _ in 0..2 {
        let result = recover(&mut unit, &mut disk, &rules(), &vehicle, &BTreeSet::new());
        assert_eq!(error(result), Failure::Unsettled(Refusal::OtherSource));
        for copy in place.copies("s2") {
            let _ = fs::remove_file(copy);
        }
    }
    assert!(unit.calls.is_empty());
    assert!(good(disk.open_change()).is_some());
}

#[test]
fn one_damaged_copy_is_enough_to_recover_and_is_reported() {
    let place = Place::new();
    let (mut unit, mut disk) = unanswered(&place);
    fs::write(&place.copies("s2")[0], b"damaged").unwrap();
    let outcome = good(settle(&mut unit, &mut disk)).unwrap();
    assert_eq!(outcome.state(), ChangeState::Verified);
    let notes = disk.take_notes();
    assert_eq!(
        notes,
        ["the first copy of snapshot s2 is damaged; the other one was used"]
    );
}

#[test]
fn a_change_whose_snapshot_is_lost_is_closed_by_a_person_and_never_forgotten() {
    let place = Place::new();
    let (mut unit, mut disk) = unanswered(&place);
    let typed = closing_phrase(LIGHTS);
    place.lose("s1");
    place.lose("s2");
    let Failure::Ended(looked) = error(settle(&mut unit, &mut disk)) else {
        panic!("not looked at");
    };
    let text = looked.to_string();
    assert!(text.contains("holds the new value"), "{text}");
    assert!(text.contains(&typed), "{text}");
    assert!(close_unknown(&mut disk, &looked, "yes").is_err());
    drop(disk);
    let mut disk = place.start();
    assert!(good(disk.open_change()).is_some());

    good(close_unknown(&mut disk, &looked, &typed));
    drop(disk);
    let mut disk = place.start();
    assert!(good(disk.open_change()).is_none());
    let nothing = undo(&mut unit, &mut disk, &rules(), &at(2010, "s3"));
    assert_eq!(error(nothing), Refusal::NothingToUndo);

    // Changes are possible again, but no later snapshot is taken for the first state of the unit.
    let off = change(LIGHTS, "welcome light", "off");
    let next = good(plan(&mut unit, &mut disk, &rules(), &at(2020, "s4"), &off));
    good(go(&mut unit, &mut disk, 2030, "s5", &next));
    let context = at(2040, "s6");
    let missing = restore_plans(&mut unit, &mut disk, &rules(), &context, None);
    assert_eq!(error(missing), Refusal::NoOriginal);
    let restore = restore_plans(&mut unit, &mut disk, &rules(), &context, Some("s4"));
    assert_eq!(good(restore).plans.len(), 1);
}

#[test]
fn another_kind_of_unit_is_refused_before_anything_is_saved() {
    let place = Place::new();
    let mut disk = place.start();
    let mut unit = FakeUnit::new();
    unit.id
        .answers
        .insert(VERSION, vec![0x00, 0x6E, 0x0B, 0x28]);
    let result = plan(
        &mut unit,
        &mut disk,
        &rules(),
        &at(1000, "s1"),
        &lights_on(),
    );
    assert_eq!(error(result), Refusal::OtherKind("Evo".into()));
    assert!(!place.copies("s1").iter().any(|copy| copy.exists()));
}
