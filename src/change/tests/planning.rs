//! What may be planned, and what undo and restore make of the past.

use super::fake::*;
use crate::change::*;
use crate::common::ZoneId;
use crate::knowledge::{Choice, Field};
use crate::store::*;

fn try_plan(unit: &mut FakeUnit, rules: &Rules, change: &Change) -> Result<Plan, Refusal> {
    plan(
        unit,
        &mut FakeVault::default(),
        rules,
        &at(1000, "s1"),
        change,
    )
}

fn refusal(rules: &Rules, change: &Change) -> Refusal {
    error(try_plan(&mut FakeUnit::new(), rules, change))
}

#[test]
fn a_plan_holds_one_field_both_values_and_an_expiry() {
    let (_, vault, plan, typed) = planned();
    assert_eq!((plan.zone, plan.field.as_str()), (LIGHTS, "welcome light"));
    assert_eq!(
        (plan.old_choice.as_str(), plan.new_choice.as_str()),
        ("off", "on")
    );
    assert_eq!(
        (plan.old.as_slice(), plan.new.as_slice()),
        (&LIGHTS_OFF[..], &LIGHTS_ON[..])
    );
    assert_eq!(
        (plan.created_at, plan.expires_at),
        (1000, 1000 + PLAN_SECONDS)
    );
    assert!(vault.snapshots[&plan.snapshot].zones.len() == 6);
    assert_eq!(typed, "change zone 2100 welcome light to on");
}

#[test]
fn only_writable_zones_and_the_deny_list_wins() {
    let mut rules = rules();
    rules.writable.extend([AIRBAG, VIN, CLOCK]);
    assert_eq!(
        refusal(&rules, &change(AIRBAG, "airbag", "off")),
        Refusal::Denied(AIRBAG)
    );
    assert_eq!(
        refusal(&rules, &change(VIN, "vin", "off")),
        Refusal::Identity(VIN)
    );
    assert_eq!(
        refusal(&rules, &change(CLOCK, "clock", "on")),
        Refusal::Volatile(CLOCK)
    );
    rules.writable.clear();
    assert_eq!(refusal(&rules, &lights_on()), Refusal::NotWritable(LIGHTS));
}

#[test]
fn a_zone_that_differs_between_two_readings_is_refused_unless_listed() {
    let mut unit = FakeUnit::new();
    unit.ticking.insert(CLOCK);
    assert!(try_plan(&mut unit, &rules(), &lights_on()).is_ok());
    unit.ticking.insert(WINDOWS);
    let refused = error(try_plan(&mut unit, &rules(), &lights_on()));
    assert_eq!(refused, Refusal::Unstable(vec![WINDOWS]));
    assert!(refused.to_string().contains("zone 2101"));
}

#[test]
fn a_listed_zone_may_change_its_refusal_code_between_readings_but_not_come_and_go() {
    struct Flaky(FakeUnit, ZoneRead);
    impl Unit for Flaky {
        fn identify(&mut self) -> Result<UnitId, LinkLost> {
            self.0.identify()
        }
        fn zones(&self) -> Vec<ZoneId> {
            self.0.zones()
        }
        fn read(&mut self, zone: ZoneId) -> Result<ZoneRead, LinkLost> {
            let read = self.0.read(zone);
            if zone == CLOCK {
                self.0.zones.insert(CLOCK, self.1.clone());
            }
            read
        }
        fn faults(&mut self) -> Result<FaultRead, LinkLost> {
            self.0.faults()
        }
        fn conditions(&mut self) -> Result<Conditions, LinkLost> {
            self.0.conditions()
        }
    }
    let attempt = |first, second| {
        let mut unit = FakeUnit::new();
        unit.zones.insert(CLOCK, first);
        plan(
            &mut Flaky(unit, second),
            &mut FakeVault::default(),
            &rules(),
            &at(1000, "s1"),
            &lights_on(),
        )
    };
    let none = |code| ZoneRead::NotAvailable { code };
    assert!(attempt(none(0x31), none(0x22)).is_ok());
    assert_eq!(
        error(attempt(ZoneRead::Bytes(vec![0, 1]), none(0x22))),
        Refusal::Unstable(vec![CLOCK])
    );
}

#[test]
fn a_target_without_data_is_refused() {
    assert_eq!(
        refusal(&rules(), &change(ABSENT, "absent", "on")),
        Refusal::NoZone(ABSENT)
    );
    let mut unit = FakeUnit::new();
    unit.zones.remove(&LIGHTS);
    assert_eq!(
        error(try_plan(&mut unit, &rules(), &lights_on())),
        Refusal::NoZone(LIGHTS)
    );
}

#[test]
fn a_field_that_is_unknown_or_defined_twice_is_refused() {
    let count = |rules: &Rules, field: &str| match refusal(rules, &change(LIGHTS, field, "on")) {
        Refusal::FieldCount { count, .. } => count,
        other => panic!("{other}"),
    };
    let mut rules = rules();
    assert_eq!(count(&rules, "nothing"), 0);
    rules.fields.push(rules.fields[0].clone());
    assert_eq!(count(&rules, "welcome light"), 2);
}

#[test]
fn a_definition_for_another_length_is_refused() {
    let mut unit = FakeUnit::new();
    unit.set(LIGHTS, &[0x8F, 0x01, 0x00]);
    assert_eq!(
        error(try_plan(&mut unit, &rules(), &lights_on())),
        Refusal::OtherLayout(LIGHTS)
    );
}

#[test]
fn an_unknown_choice_or_an_unchanged_value_is_refused() {
    assert_eq!(
        refusal(&rules(), &change(LIGHTS, "welcome light", "purple")),
        Refusal::Encoding("there is no choice named \"purple\"".into())
    );
    assert_eq!(
        refusal(&rules(), &change(LIGHTS, "welcome light", "off")),
        Refusal::AlreadySet(LIGHTS)
    );
}

#[test]
fn a_present_value_that_cannot_be_put_back_is_refused() {
    let mut unit = FakeUnit::new();
    unit.set(LIGHTS, &[0xBF, 0x01]);
    let not_certain = |refusal: Refusal| {
        assert!(
            matches!(refusal, Refusal::PresentValue { zone: LIGHTS, .. }),
            "{refusal}"
        );
    };
    not_certain(error(try_plan(&mut unit, &rules(), &lights_on())));
    let mut twice = rules();
    let same = Choice {
        name: "also off".into(),
        bits: 0,
    };
    twice.fields[0].choices.push(same);
    not_certain(refusal(&twice, &lights_on()));

    /// Goes one way only.
    fn one_way(field: &Field, old: &[u8], choice: &str) -> Result<Vec<u8>, String> {
        match choice {
            "off" => Ok(vec![0x80, 0x01]),
            _ => rules::encode(field, old, choice),
        }
    }
    let one_way = Rules {
        encode: one_way,
        ..rules()
    };
    not_certain(refusal(&one_way, &lights_on()));
}

#[test]
fn an_encoder_that_touches_other_bits_or_the_length_is_caught() {
    fn wide(field: &Field, old: &[u8], choice: &str) -> Result<Vec<u8>, String> {
        let mut new = rules::encode(field, old, choice)?;
        if choice == "on" {
            new[1] ^= 0x80;
        }
        Ok(new)
    }
    fn long(field: &Field, old: &[u8], choice: &str) -> Result<Vec<u8>, String> {
        let mut new = rules::encode(field, old, choice)?;
        if choice == "on" {
            new.push(0);
        }
        Ok(new)
    }
    let with = |encode| Rules { encode, ..rules() };
    assert_eq!(
        refusal(&with(wide), &lights_on()),
        Refusal::TouchesMore(LIGHTS)
    );
    assert_eq!(
        refusal(&with(long), &lights_on()),
        Refusal::OtherLength(LIGHTS)
    );
}

#[test]
fn a_unit_without_a_serial_number_is_refused() {
    // Missing, empty, and what a unit gives when nobody ever stored one.
    for serial in [
        None,
        Some(vec![]),
        Some(vec![0xFF; 8]),
        Some(vec![0; 8]),
        Some(b"  ".to_vec()),
    ] {
        let mut unit = FakeUnit::new();
        unit.id.answers.remove(&SERIAL);
        unit.id
            .answers
            .extend(serial.map(|serial| (SERIAL, serial)));
        assert_eq!(
            error(try_plan(&mut unit, &rules(), &lights_on())),
            Refusal::NoSerial
        );
    }
    let mut unit = FakeUnit::new();
    unit.id.answers.insert(0xF187, vec![]);
    assert!(try_plan(&mut unit, &rules(), &lights_on()).is_ok());
}

#[test]
fn rules_count_only_for_the_kind_of_unit_they_were_made_for() {
    let with = |version: &[u8]| {
        let mut unit = FakeUnit::new();
        unit.id.answers.insert(VERSION, version.to_vec());
        unit
    };
    // Same module, same zone, same length, but another supplier, another software or too short to tell.
    for version in [
        &[0x00, 0x03, 0x28, 0x53][..],
        &[0x00, 0x0D, 0x28, 0x54],
        &[0x00, 0x0D, 0x28],
        &[],
    ] {
        let mut unit = with(version);
        let refused = error(try_plan(&mut unit, &rules(), &lights_on()));
        assert_eq!(refused, Refusal::OtherKind("Evo".into()));
        assert_eq!(unit.calls, ["identify"]);
    }
    assert!(try_plan(&mut with(&[0x00, 0x0D, 0x31, 0x13]), &rules(), &lights_on()).is_ok());

    let mut unmarked = rules();
    unmarked.kind.marks.clear();
    assert_eq!(
        refusal(&unmarked, &lights_on()),
        Refusal::OtherKind("Evo".into())
    );
    let mut radio = rules();
    radio.kind.module = "radio".into();
    assert_eq!(refusal(&radio, &lights_on()), Refusal::OtherModule);
}

#[test]
fn a_snapshot_that_is_not_kept_intact_stops_the_plan() {
    for (step, nth) in [("open", 0), ("save", 0), ("load", 0)] {
        let mut vault = FakeVault {
            fail: Some((step, nth, false)),
            ..FakeVault::default()
        };
        let result = plan(
            &mut FakeUnit::new(),
            &mut vault,
            &rules(),
            &at(1000, "s1"),
            &lights_on(),
        );
        assert_eq!(
            error(result),
            Refusal::Vault(VaultError(format!("{step} failed")))
        );
    }
    let mut vault = FakeVault {
        spoils: true,
        ..FakeVault::default()
    };
    let result = plan(
        &mut FakeUnit::new(),
        &mut vault,
        &rules(),
        &at(1000, "s1"),
        &lights_on(),
    );
    assert_eq!(error(result), Refusal::SnapshotNotKept);
}

#[test]
fn a_lost_connection_at_any_step_stops_the_plan() {
    let mut clean = FakeUnit::new();
    assert!(try_plan(&mut clean, &rules(), &lights_on()).is_ok());
    assert_eq!(clean.calls.len(), 14);
    for index in 0..clean.calls.len() {
        let mut unit = FakeUnit::new();
        unit.fail_at = Some((index, When::After));
        assert!(matches!(
            error(try_plan(&mut unit, &rules(), &lights_on())),
            Refusal::Link(_)
        ));
    }
}

#[test]
fn nothing_can_be_planned_while_a_change_is_open() {
    let (mut unit, mut vault, open, _) = planned();
    vault.journal.push((open, ChangeState::Unknown));
    let (rules, context) = (rules(), at(1001, "s2"));
    let expected = Refusal::OpenChange(LIGHTS);
    assert_eq!(
        error(plan(&mut unit, &mut vault, &rules, &context, &lights_on())),
        expected
    );
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules, &context)),
        expected
    );
    assert_eq!(
        error(restore_plans(&mut unit, &mut vault, &rules, &context, None)),
        expected
    );
    assert!(unit.calls.is_empty());
}

/// The light was switched on by a verified change.
fn changed() -> (FakeUnit, FakeVault) {
    let (mut unit, mut vault, plan, typed) = planned();
    apply(
        &mut unit,
        &mut vault,
        &rules(),
        &at(1010, "s2"),
        &plan,
        &typed,
    )
    .unwrap();
    unit.reconnect();
    (unit, vault)
}

#[test]
fn undo_plans_the_old_bytes_and_can_be_undone() {
    let (mut unit, mut vault) = changed();
    let back = undo(&mut unit, &mut vault, &rules(), &at(1020, "s3")).unwrap();
    assert_eq!(back.new, LIGHTS_OFF);
    assert_eq!(phrase(&back), "change zone 2100 welcome light to off");
    apply(
        &mut unit,
        &mut vault,
        &rules(),
        &at(1030, "s4"),
        &back,
        &phrase(&back),
    )
    .unwrap();
    assert!(unit.holds(LIGHTS, &LIGHTS_OFF));
    unit.reconnect();
    let again = undo(&mut unit, &mut vault, &rules(), &at(1040, "s5")).unwrap();
    assert_eq!(again.new, LIGHTS_ON);
}

#[test]
fn undo_is_refused_without_a_change_after_another_change_and_for_another_unit() {
    let (mut unit, mut vault, _, _) = planned();
    let (rules, context) = (rules(), at(1020, "s3"));
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules, &context)),
        Refusal::NothingToUndo
    );

    let (mut unit, mut vault) = changed();
    unit.set(LIGHTS, &[0x9F, 0x02]);
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules, &context)),
        Refusal::ChangedSince(LIGHTS)
    );

    let (mut unit, mut vault) = changed();
    unit.id.answers.insert(0xF18C, b"SERIAL-B".to_vec());
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules, &context)),
        Refusal::NothingToUndo
    );

    let (mut unit, mut vault) = changed();
    let vehicle = Context {
        simulated: false,
        ..context.clone()
    };
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules, &vehicle)),
        Refusal::OtherSource
    );

    // The definition was corrected in between: "off" now stands for other bits.
    let (mut unit, mut vault) = changed();
    let mut corrected = rules.clone();
    corrected.fields[0].choices[0].bits = 0x20;
    assert_eq!(
        error(undo(&mut unit, &mut vault, &corrected, &context)),
        Refusal::AlteredPlan
    );

    let (mut unit, mut vault) = changed();
    let mut stricter = rules.clone();
    stricter.denied.insert(LIGHTS);
    assert_eq!(
        error(undo(&mut unit, &mut vault, &stricter, &context)),
        Refusal::Denied(LIGHTS)
    );
}

#[test]
fn restore_uses_the_original_and_never_plans_protected_zones() {
    let (mut unit, mut vault, _, _) = planned();
    unit.set(LIGHTS, &[0x00, 0x00]);
    unit.set(WINDOWS, &[0x01, 0x22]);
    unit.set(AIRBAG, &[0x00]);
    unit.set(CLOCK, &[0x09, 0x09]);
    unit.set(VIN, b"OTHER-VIN");
    unit.zones.insert(0x2500, ZoneRead::Bytes(vec![1]));
    let restore = restore_plans(&mut unit, &mut vault, &rules(), &at(1020, "s2"), None).unwrap();
    assert_eq!(restore.from, "s1");
    let zones: Vec<_> = restore
        .plans
        .iter()
        .map(|p| (p.zone, p.field.as_str(), p.new_choice.as_str()))
        .collect();
    assert_eq!(
        zones,
        [(LIGHTS, WHOLE_ZONE, "s1"), (WINDOWS, WHOLE_ZONE, "s1")]
    );
    assert_eq!(restore.plans[0].new, LIGHTS_OFF);
    assert_eq!(
        restore.not_planned,
        [
            (CLOCK, Refusal::Volatile(CLOCK)),
            (AIRBAG, Refusal::Denied(AIRBAG)),
            (0x2500, Refusal::NotWritable(0x2500)),
            (VIN, Refusal::Identity(VIN)),
        ]
    );
}

#[test]
fn restore_shows_a_zone_that_is_missing_or_has_another_length() {
    let (mut unit, mut vault, _, _) = planned();
    unit.set(LIGHTS, &[0x8F]);
    unit.zones
        .insert(WINDOWS, ZoneRead::NotAvailable { code: 0x31 });
    let restore =
        restore_plans(&mut unit, &mut vault, &rules(), &at(1020, "s2"), Some("s1")).unwrap();
    assert!(restore.plans.is_empty());
    assert_eq!(
        restore.not_planned,
        [
            (LIGHTS, Refusal::OtherLength(LIGHTS)),
            (WINDOWS, Refusal::NoZone(WINDOWS)),
        ]
    );
}

#[test]
fn a_snapshot_of_another_unit_module_or_source_is_refused() {
    let attempt = |spoil: fn(&mut Snapshot)| {
        let (mut unit, mut vault, _, _) = planned();
        spoil(vault.snapshots.get_mut("s1").unwrap());
        unit.set(LIGHTS, &LIGHTS_ON);
        error(restore_plans(
            &mut unit,
            &mut vault,
            &rules(),
            &at(1020, "s2"),
            None,
        ))
    };
    assert_eq!(
        attempt(|s| s.unit.module = "radio".into()),
        Refusal::OtherModule
    );
    assert_eq!(
        attempt(|s| s.unit.profile = "volvo".into()),
        Refusal::OtherModule
    );
    assert_eq!(attempt(|s| s.unit.answers.clear()), Refusal::OtherUnit);
    assert_eq!(attempt(|s| s.simulated = false), Refusal::OtherSource);
}

#[test]
fn restore_without_an_original_or_with_a_damaged_one_is_refused() {
    let (rules, context) = (rules(), at(1020, "s2"));
    let mut unit = FakeUnit::new();
    let mut vault = FakeVault::default();
    assert_eq!(
        error(restore_plans(&mut unit, &mut vault, &rules, &context, None)),
        Refusal::NoOriginal
    );
    let (mut unit, mut vault, _, _) = planned();
    vault.snapshots.clear();
    assert_eq!(
        error(restore_plans(&mut unit, &mut vault, &rules, &context, None)),
        Refusal::Vault(VaultError("snapshot s1 is missing or damaged".into()))
    );
}

#[test]
fn a_restore_goes_zone_by_zone_and_can_be_undone() {
    let (mut unit, mut vault, _, _) = planned();
    unit.set(LIGHTS, &[0x00, 0x00]);
    unit.set(WINDOWS, &[0x01, 0x22]);
    let restore = restore_plans(&mut unit, &mut vault, &rules(), &at(1020, "s2"), None).unwrap();
    let mut step = 2;
    let results = apply_each(
        &mut unit,
        &mut vault,
        &rules(),
        &restore.plans,
        &mut |plan| {
            step += 1;
            Some(Approval {
                typed: phrase(plan),
                context: at(1020 + step, &format!("s{step}")),
            })
        },
    );
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 2);
    assert!(unit.holds(LIGHTS, &LIGHTS_OFF) && unit.holds(WINDOWS, &[0x00, 0x22]));
    let back = undo(&mut unit, &mut vault, &rules(), &at(1030, "s9")).unwrap();
    assert_eq!((back.zone, back.new), (WINDOWS, vec![0x01, 0x22]));
}

#[test]
fn a_restore_stops_at_the_first_problem_or_when_the_person_stops() {
    let start = || {
        let (mut unit, mut vault, _, _) = planned();
        unit.set(LIGHTS, &[0x00, 0x00]);
        unit.set(WINDOWS, &[0x01, 0x22]);
        let restore =
            restore_plans(&mut unit, &mut vault, &rules(), &at(1020, "s2"), None).unwrap();
        unit.reconnect();
        (unit, vault, restore.plans)
    };
    let (mut unit, mut vault, plans) = start();
    unit.on_write = OnWrite::Refuse;
    let results = apply_each(&mut unit, &mut vault, &rules(), &plans, &mut |plan| {
        Some(Approval {
            typed: phrase(plan),
            context: at(1021, &format!("restore {:04X}", plan.zone)),
        })
    });
    assert_eq!((results.len(), unit.writes()), (1, 1));
    assert!(results[0].is_err());

    let (mut unit, mut vault, plans) = start();
    let results = apply_each(&mut unit, &mut vault, &rules(), &plans, &mut |_| None);
    assert!(results.is_empty() && unit.calls.is_empty());
}

#[test]
fn a_plan_says_whether_it_is_for_the_simulator() {
    for simulated in [true, false] {
        let context = Context {
            simulated,
            ..at(1000, "s1")
        };
        let plan = plan(
            &mut FakeUnit::new(),
            &mut FakeVault::default(),
            &rules(),
            &context,
            &lights_on(),
        )
        .unwrap();
        assert_eq!(plan.simulated, simulated);
    }
}

#[test]
fn a_restore_stops_after_a_change_that_brought_a_fault_code() {
    let (mut unit, mut vault, _, _) = planned();
    unit.set(LIGHTS, &[0x00, 0x00]);
    unit.set(WINDOWS, &[0x01, 0x22]);
    let restore = restore_plans(&mut unit, &mut vault, &rules(), &at(1020, "s2"), None).unwrap();
    unit.on_write = OnWrite::StoreWithFault;
    let results = apply_each(
        &mut unit,
        &mut vault,
        &rules(),
        &restore.plans,
        &mut |plan| {
            Some(Approval {
                typed: phrase(plan),
                context: at(1021, &format!("restore {:04X}", plan.zone)),
            })
        },
    );
    assert_eq!(results.len(), 1);
    assert!(results[0].is_ok());
}

#[test]
fn a_zone_that_never_answers_is_kept_as_such_and_cannot_be_planned() {
    let mut unit = FakeUnit::new();
    unit.zones.insert(WINDOWS, ZoneRead::Silent);
    // Silent both times is one state, so the snapshot is good for the other zones.
    let plan = try_plan(&mut unit, &rules(), &lights_on()).unwrap();
    assert_eq!(plan.zone, LIGHTS);
    let windows = change(WINDOWS, "remote windows", "on");
    let refused = error(try_plan(&mut unit, &rules(), &windows));
    assert_eq!(refused, Refusal::NoZone(WINDOWS));
}
