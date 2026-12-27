//! Hostile tests against the public functions: faults in pairs, repeated and reordered calls, odd units and odd files.
//! Each test states correct behaviour.

use super::fake::*;
use crate::change::*;
use crate::common::ZoneId;
use crate::store::*;
use std::collections::BTreeSet;

fn ctx(now: u64, name: &str) -> Context {
    at(now, name)
}

fn settle(
    unit: &mut FakeUnit,
    vault: &mut FakeVault,
    now: u64,
) -> Result<Option<Outcome>, Failure> {
    recover(unit, vault, &rules(), &ctx(now, "u"), &BTreeSet::new())
}

fn go(
    unit: &mut FakeUnit,
    vault: &mut FakeVault,
    rules: &Rules,
    context: &Context,
    plan: &Plan,
) -> Result<Outcome, Failure> {
    apply(unit, vault, rules, context, plan, &phrase(plan))
}

/// The light was switched on, and the connection is fresh.
fn changed() -> (FakeUnit, FakeVault) {
    let (mut unit, mut vault, plan, _) = planned();
    go(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &plan).unwrap();
    unit.reconnect();
    (unit, vault)
}

// Faults in pairs.

#[test]
fn a_link_fault_together_with_a_store_fault_never_closes_the_entry_wrongly() {
    for index in 0..26 {
        for when in [When::Before, When::During, When::After] {
            for took_effect in [false, true] {
                let (mut unit, mut vault, plan, _) = planned();
                unit.fail_at = Some((index, when));
                vault.fail = Some(("mark", 0, took_effect));
                let result = go(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &plan);
                assert!(result.is_err());
                assert!(unit.writes() <= 1);
                assert!(matches!(
                    vault.last_state(),
                    None | Some(ChangeState::Intended | ChangeState::Unknown)
                ));

                unit.reconnect();
                vault.works_again();
                let again = go(&mut unit, &mut vault, &rules(), &ctx(1011, "s3"), &plan);
                if index >= 17 {
                    assert_eq!(error(again), Refusal::OpenChange(LIGHTS).into());
                    assert_eq!(unit.writes(), 0);
                }
            }
        }
    }
}

#[test]
fn a_recover_that_breaks_anywhere_can_be_run_again() {
    for index in 0..8 {
        for when in [When::Before, When::After] {
            let (mut unit, mut vault, plan, _) = planned();
            unit.fail_at = Some((18, When::After));
            assert!(go(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &plan).is_err());
            unit.reconnect();
            unit.fail_at = Some((index, when));
            assert!(settle(&mut unit, &mut vault, 1020).is_err());
            assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
            unit.reconnect();
            let outcome = settle(&mut unit, &mut vault, 1030).unwrap();
            assert_eq!(outcome.unwrap().holds, Holds::New);
            assert_eq!(vault.last_state(), Some(ChangeState::Verified));
            assert_eq!(unit.writes(), 0);
        }
    }
}

#[test]
fn an_undo_that_breaks_anywhere_writes_at_most_once_and_settles() {
    for index in 0..26 {
        let (mut unit, mut vault) = changed();
        let back = undo(&mut unit, &mut vault, &rules(), &ctx(1020, "s3")).unwrap();
        unit.reconnect();
        unit.fail_at = Some((index, When::After));
        assert!(go(&mut unit, &mut vault, &rules(), &ctx(1030, "s4"), &back).is_err());
        assert!(unit.writes() <= 1);
        unit.reconnect();
        settle(&mut unit, &mut vault, 1040).unwrap();
        let expected = if index >= 18 { LIGHTS_OFF } else { LIGHTS_ON };
        assert!(unit.holds(LIGHTS, &expected));
        assert!(vault.open_change().unwrap().is_none());
    }
}

// Repeated and reordered calls.

#[test]
fn the_same_plan_applied_twice_writes_once() {
    let (mut unit, mut vault, plan, _) = planned();
    go(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &plan).unwrap();
    let again = go(&mut unit, &mut vault, &rules(), &ctx(1011, "s3"), &plan);
    assert_eq!(error(again), Refusal::ChangedSince(LIGHTS).into());
    assert_eq!(unit.writes(), 1);
}

#[test]
fn two_plans_made_side_by_side_cannot_overwrite_each_other() {
    let mut both = rules();
    let mut second = both.fields[0].clone();
    second.name = "door light".into();
    second.mask = 0x40;
    second.choices[0].bits = 0;
    second.choices[1].bits = 0x40;
    both.fields.push(second);
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    let first = plan(&mut unit, &mut vault, &both, &ctx(1000, "a"), &lights_on()).unwrap();
    let door = change(LIGHTS, "door light", "on");
    let other = plan(&mut unit, &mut vault, &both, &ctx(1001, "b"), &door).unwrap();
    go(&mut unit, &mut vault, &both, &ctx(1010, "c"), &first).unwrap();
    let late = go(&mut unit, &mut vault, &both, &ctx(1011, "d"), &other);
    assert_eq!(error(late), Refusal::ChangedSince(LIGHTS).into());
    assert!(unit.holds(LIGHTS, &LIGHTS_ON));
}

#[test]
fn rules_that_became_stricter_after_the_plan_win() {
    let tighten: [fn(&mut Rules); 6] = [
        |rules| rules.kind.marks[0].any_of.clear(),
        |rules| rules.denied.extend([LIGHTS]),
        |rules| rules.identity.extend([LIGHTS]),
        |rules| rules.volatile.extend([LIGHTS]),
        |rules| rules.writable.clear(),
        |rules| rules.fields.clear(),
    ];
    for tighten in tighten {
        let (mut unit, mut vault, plan, _) = planned();
        let mut stricter = rules();
        tighten(&mut stricter);
        assert!(go(&mut unit, &mut vault, &stricter, &ctx(1010, "s2"), &plan).is_err());
        assert!(unit.calls.is_empty() && vault.journal.is_empty());
    }
}

#[test]
fn the_largest_times_do_not_overflow() {
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    let context = ctx(u64::MAX, "s1");
    let last = plan(&mut unit, &mut vault, &rules(), &context, &lights_on()).unwrap();
    let result = go(&mut unit, &mut vault, &rules(), &ctx(u64::MAX, "s2"), &last);
    assert_eq!(error(result), Refusal::Expired.into());
}

#[test]
fn a_definition_with_impossible_numbers_never_lets_a_foreign_bit_through() {
    fn flip_all(_: &Field, old: &[u8], choice: &str) -> Result<Vec<u8>, String> {
        Ok(match choice {
            "on" => old.iter().map(|byte| !byte).collect(),
            _ => old.to_vec(),
        })
    }
    for (first, width) in [(0, 0), (0, 1), (1, 1), (usize::MAX, 8), (0, usize::MAX)] {
        let mut odd = rules();
        odd.encode = flip_all;
        odd.decode = |_, _| Ok("off".into());
        odd.fields[0].first = first;
        odd.fields[0].width = width;
        odd.fields[0].mask = 0xFF;
        let result = plan(
            &mut FakeUnit::new(),
            &mut FakeVault::default(),
            &odd,
            &ctx(1000, "s1"),
            &lights_on(),
        );
        assert_eq!(error(result), Refusal::TouchesMore(LIGHTS));
    }
}

// Rules of the design without a test so far.

#[test]
fn a_plan_changes_one_field_even_when_the_field_has_the_reserved_name() {
    let (mut unit, mut vault, _, _) = planned();
    // Every bit of the zone differs from s1, in and outside the defined setting.
    unit.set(LIGHTS, &[0x70, 0xFE]);
    let request = change(LIGHTS, WHOLE_ZONE, "s1");
    let result = plan(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &request);
    assert!(result.is_err(), "plan() replaced a whole zone");
}

#[test]
fn a_snapshot_without_the_target_zone_does_not_become_the_original() {
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    // The unit is busy during the first attempt and gives everything during the second.
    unit.zones
        .insert(LIGHTS, ZoneRead::NotAvailable { code: 0x22 });
    let first = plan(
        &mut unit,
        &mut vault,
        &rules(),
        &ctx(1000, "s1"),
        &lights_on(),
    );
    assert_eq!(error(first), Refusal::NoZone(LIGHTS));
    unit.set(LIGHTS, &LIGHTS_OFF);
    let good = plan(
        &mut unit,
        &mut vault,
        &rules(),
        &ctx(1001, "s2"),
        &lights_on(),
    )
    .unwrap();
    go(&mut unit, &mut vault, &rules(), &ctx(1010, "s3"), &good).unwrap();
    let restore = restore_plans(&mut unit, &mut vault, &rules(), &ctx(1020, "s4"), None).unwrap();
    assert_eq!(restore.plans.len(), 1, "no way back to the first value");
}

#[test]
fn a_zone_that_appears_after_the_write_is_reported() {
    struct Grows(FakeUnit);
    impl Unit for Grows {
        fn identify(&mut self) -> Result<UnitId, LinkLost> {
            self.0.identify()
        }
        fn zones(&self) -> Vec<ZoneId> {
            self.0.zones()
        }
        fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost> {
            self.0.read(zone)
        }
        fn faults(&mut self) -> Result<FaultRead, LinkLost> {
            self.0.faults()
        }
        fn conditions(&mut self) -> Result<Conditions, LinkLost> {
            self.0.conditions()
        }
    }
    impl WritableUnit for Grows {
        fn unlock(&mut self) -> Result<WriteAnswer, LinkLost> {
            self.0.unlock()
        }
        fn write(&mut self, zone: ZoneId, bytes: &[u8]) -> Result<WriteAnswer, LinkLost> {
            self.0.set(0x2999, &[1]);
            self.0.write(zone, bytes)
        }
    }
    let (unit, mut vault, plan, typed) = planned();
    let context = ctx(1010, "s2");
    let result = apply(
        &mut Grows(unit),
        &mut vault,
        &rules(),
        &context,
        &plan,
        &typed,
    );
    let text = error(result).to_string();
    assert!(text.contains("2999"), "{text}");
}

// After an unknown outcome.

/// The answer to the write was lost, but the unit stored the value.
fn unanswered() -> (FakeUnit, FakeVault) {
    let (mut unit, mut vault, plan, _) = planned();
    unit.fail_at = Some((18, When::After));
    assert!(go(&mut unit, &mut vault, &rules(), &ctx(1010, "s2"), &plan).is_err());
    unit.reconnect();
    assert!(unit.holds(LIGHTS, &LIGHTS_ON));
    (unit, vault)
}

#[test]
fn recover_does_not_say_nothing_was_written_when_the_link_breaks() {
    let (mut unit, mut vault) = unanswered();
    unit.fail_at = Some((0, When::Before));
    let failure = error(settle(&mut unit, &mut vault, 1020));
    let text = failure.to_string();
    assert!(!text.contains("nothing was written"), "{text}");
}

#[test]
fn recover_does_not_say_nothing_was_written_when_the_store_fails() {
    for step in ["open", "load"] {
        let (mut unit, mut vault) = unanswered();
        vault.fail = Some((step, 0, false));
        let failure = error(settle(&mut unit, &mut vault, 1020));
        let text = failure.to_string();
        assert!(!text.contains("nothing was written"), "{step}: {text}");
    }
}

#[test]
fn recover_with_a_damaged_snapshot_still_says_which_value_the_unit_holds() {
    let (mut unit, mut vault) = unanswered();
    vault.snapshots.remove("s2");
    let text = error(settle(&mut unit, &mut vault, 1020)).to_string();
    // The journal entry itself holds the old and the new bytes.
    assert!(text.contains("holds the new value"), "{text}");
    assert!(vault.open_change().unwrap().is_some());
}

/// Applies, lets `after` alter the unit, and recovers with every zone the outcome named accepted.
fn follow_the_advice(after: fn(&mut FakeUnit)) -> Result<Option<Outcome>, Failure> {
    let (mut unit, mut vault) = unanswered();
    after(&mut unit);
    let first = error(settle(&mut unit, &mut vault, 1020));
    let Failure::Ended(outcome) = first else {
        panic!("{first}")
    };
    assert!(outcome.to_string().contains("run recover again and name"));
    let accepted = outcome.changed.into_iter().collect();
    recover(&mut unit, &mut vault, &rules(), &ctx(1030, "u"), &accepted)
}

#[test]
fn the_advice_to_accept_a_neighbour_works_when_only_its_refusal_code_changed() {
    // "Not supported" became "conditions not correct", for example because the ignition is in another position.
    let result = follow_the_advice(|unit| {
        unit.zones
            .insert(ABSENT, ZoneRead::NotAvailable { code: 0x22 });
    });
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn the_advice_to_accept_a_neighbour_works_when_it_no_longer_answers() {
    let result = follow_the_advice(|unit| {
        unit.zones
            .insert(WINDOWS, ZoneRead::NotAvailable { code: 0x22 });
    });
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_neighbour_changed_by_a_write_that_missed_its_target_comes_with_a_way_back() {
    struct Misses(FakeUnit);
    impl Unit for Misses {
        fn identify(&mut self) -> Result<UnitId, LinkLost> {
            self.0.identify()
        }
        fn zones(&self) -> Vec<ZoneId> {
            self.0.zones()
        }
        fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost> {
            self.0.read(zone)
        }
        fn faults(&mut self) -> Result<FaultRead, LinkLost> {
            self.0.faults()
        }
        fn conditions(&mut self) -> Result<Conditions, LinkLost> {
            self.0.conditions()
        }
    }
    impl WritableUnit for Misses {
        fn unlock(&mut self) -> Result<WriteAnswer, LinkLost> {
            self.0.unlock()
        }
        fn write(&mut self, _: ZoneId, bytes: &[u8]) -> Result<WriteAnswer, LinkLost> {
            self.0.write(WINDOWS, bytes)
        }
    }
    let (unit, mut vault, plan, typed) = planned();
    let mut unit = Misses(unit);
    let context = ctx(1010, "s2");
    let result = apply(&mut unit, &mut vault, &rules(), &context, &plan, &typed);
    assert!(unit.0.holds(WINDOWS, &LIGHTS_ON));
    let text = error(result).to_string();
    assert!(text.contains("2101"), "{text}");
    assert!(text.contains("s2"), "no snapshot to go back to: {text}");
}

// Identity.

#[test]
fn two_units_with_an_empty_serial_number_are_not_taken_for_one() {
    let mut unit = FakeUnit::new();
    unit.id.answers.insert(0xF18C, vec![]);
    unit.id.answers.insert(0xF191, b"HARDWARE-1".to_vec());
    let mut vault = FakeVault::default();
    let result = plan(
        &mut unit,
        &mut vault,
        &rules(),
        &ctx(1000, "s1"),
        &lights_on(),
    );
    assert_eq!(error(result), Refusal::NoSerial);
}

#[test]
fn the_phrase_tells_two_settings_of_one_zone_apart() {
    let (_, _, plan, _) = planned();
    let mut other = plan.clone();
    other.field = "door light".into();
    assert_ne!(phrase(&plan), phrase(&other));
}

#[test]
fn a_choice_name_that_ends_with_a_space_can_be_typed() {
    let mut spaced = rules();
    spaced.fields[0].choices[1].name = "on ".into();
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    let request = change(LIGHTS, "welcome light", "on ");
    let plan = plan(&mut unit, &mut vault, &spaced, &ctx(1000, "s1"), &request).unwrap();
    let result = go(&mut unit, &mut vault, &spaced, &ctx(1010, "s2"), &plan);
    assert!(result.is_ok(), "{result:?}");
}
