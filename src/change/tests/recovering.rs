//! Recover: says which value the unit holds, and closes the change only when that is proven.

use super::fake::*;
use crate::change::*;
use crate::store::*;
use std::collections::BTreeSet;

/// An open change of the light. The unit still holds the old value.
fn open(state: ChangeState) -> (FakeUnit, FakeVault) {
    let (unit, mut vault, plan, _) = planned();
    vault.journal.push((plan, state));
    (unit, vault)
}

fn try_recover(
    unit: &mut FakeUnit,
    vault: &mut FakeVault,
    rules: &Rules,
) -> Result<Option<Outcome>, Failure> {
    recover(unit, vault, rules, &at(5000, "unused"), &BTreeSet::new())
}

/// What a run found out that did not settle the change.
fn ended<T>(result: Result<T, Failure>) -> Outcome {
    match error(result) {
        Failure::Ended(outcome) => *outcome,
        other => panic!("not looked at: {other}"),
    }
}

/// Only an answer of the unit lets a person close the change, not a connection that broke.
#[test]
fn a_change_is_not_closed_when_the_unit_could_not_be_read() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    let typed = closing_phrase(LIGHTS);
    unit.fail_at = Some((1, When::Before));
    let looked = ended(try_recover(&mut unit, &mut vault, &rules()));
    assert_eq!(
        close_unknown(&mut vault, &looked, &typed),
        Err(Refusal::NotLookedAt)
    );
    unit.reconnect();
    unit.set(LIGHTS, &[0x00, 0x00]);
    let looked = ended(try_recover(&mut unit, &mut vault, &rules()));
    assert_eq!(close_unknown(&mut vault, &looked, &typed), Ok(()));
    assert_eq!(vault.last_state(), Some(ChangeState::ClosedUnknown));
}

#[test]
fn nothing_open_means_nothing_to_do() {
    let (mut unit, mut vault, _, _) = planned();
    assert_eq!(try_recover(&mut unit, &mut vault, &rules()), Ok(None));
    assert!(unit.calls.is_empty());
}

#[test]
fn old_and_new_close_the_change() {
    for state in [ChangeState::Intended, ChangeState::Unknown] {
        let (mut unit, mut vault) = open(state);
        let outcome = try_recover(&mut unit, &mut vault, &rules())
            .unwrap()
            .unwrap();
        assert_eq!(
            outcome.to_string(),
            "Zone 2100 holds the old value. No new fault codes. The setting was not changed."
        );
        assert_eq!(vault.last_state(), Some(ChangeState::NotChanged));

        let (mut unit, mut vault) = open(state);
        unit.set(LIGHTS, &LIGHTS_ON);
        let outcome = try_recover(&mut unit, &mut vault, &rules())
            .unwrap()
            .unwrap();
        assert_eq!(outcome.holds, Holds::New);
        assert_eq!(vault.last_state(), Some(ChangeState::Verified));
    }
}

#[test]
fn an_unchanged_setting_still_reports_a_changed_neighbour() {
    let (mut unit, mut vault) = open(ChangeState::Unknown);
    unit.set(WINDOWS, &[0x01, 0x22]);
    let outcome = try_recover(&mut unit, &mut vault, &rules())
        .unwrap()
        .unwrap();
    assert_eq!(outcome.state(), ChangeState::NotChanged);
    assert!(
        outcome
            .to_string()
            .contains("Unexpected change in zone 2101")
    );
}

#[test]
fn an_unknown_value_keeps_the_change_open_and_says_what_to_do() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    unit.set(LIGHTS, &[0x00, 0x00]);
    let text = error(try_recover(&mut unit, &mut vault, &rules())).to_string();
    for part in [
        "neither",
        "stays open",
        "ignition",
        "run recover",
        "snapshot s1",
        "workshop",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
    assert_eq!(unit.writes(), 0);
}

/// The write also changed the windows, and the outcome named them.
fn neighbour_changed() -> (FakeUnit, FakeVault) {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.on_write = OnWrite::AlsoChange(WINDOWS);
    let context = at(1010, "s2");
    let result = apply(&mut unit, &mut vault, &rules(), &context, &plan, &typed);
    let text = error(result).to_string();
    assert!(
        text.contains("If you accept the difference in zone 2101"),
        "{text}"
    );
    (unit, vault)
}

#[test]
fn a_changed_neighbour_stays_open_until_a_person_accepts_it_and_then_undo_works() {
    let (mut unit, mut vault) = neighbour_changed();
    assert!(try_recover(&mut unit, &mut vault, &rules()).is_err());
    assert_eq!(vault.last_state(), Some(ChangeState::Unknown));

    let accepted = BTreeSet::from([WINDOWS]);
    let context = at(5000, "unused");
    let outcome = recover(&mut unit, &mut vault, &rules(), &context, &accepted)
        .unwrap()
        .unwrap();
    assert_eq!(
        (&outcome.accepted[..], &outcome.volatile[..]),
        (&[WINDOWS][..], &[][..])
    );
    let text = outcome.to_string();
    assert!(text.contains("accepted by a person: zone 2101"), "{text}");
    assert!(!text.contains("by itself"), "{text}");
    assert_eq!(vault.last_state(), Some(ChangeState::Verified));
    let back = undo(&mut unit, &mut vault, &rules(), &at(5010, "s3")).unwrap();
    assert_eq!(back.new, LIGHTS_OFF);
    // To accept a difference does not protect the zone: it can still be put back.
    let context = at(5020, "s4");
    let restore = restore_plans(&mut unit, &mut vault, &rules(), &context, Some("s2")).unwrap();
    assert_eq!(restore.plans.len(), 2);
}

#[test]
fn a_zone_known_to_change_by_itself_is_not_accepted_when_it_vanishes() {
    let (mut unit, mut vault) = open(ChangeState::Unknown);
    unit.set(LIGHTS, &LIGHTS_ON);
    unit.zones
        .insert(CLOCK, ZoneRead::NotAvailable { code: 0x22 });
    let Failure::Ended(outcome) = error(try_recover(&mut unit, &mut vault, &rules())) else {
        panic!("not looked at");
    };
    assert_eq!(outcome.changed, [CLOCK]);
    assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
    let accepted = BTreeSet::from([CLOCK]);
    let context = at(5000, "unused");
    assert!(recover(&mut unit, &mut vault, &rules(), &context, &accepted).is_ok());
}

#[test]
fn another_unit_or_source_does_not_settle_the_change() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    unit.id.answers.insert(0xF18C, b"SERIAL-B".to_vec());
    assert_eq!(
        error(try_recover(&mut unit, &mut vault, &rules())),
        Failure::Unsettled(Refusal::OtherUnit)
    );
    let (mut unit, mut vault) = open(ChangeState::Intended);
    let vehicle = Context {
        simulated: false,
        ..at(5000, "unused")
    };
    assert_eq!(
        error(recover(
            &mut unit,
            &mut vault,
            &rules(),
            &vehicle,
            &BTreeSet::new()
        )),
        Failure::Unsettled(Refusal::OtherSource)
    );
    assert!(unit.calls.is_empty());
    assert_eq!(vault.last_state(), Some(ChangeState::Intended));

    // The journal entry knows its source also when the snapshot is gone.
    vault.snapshots.clear();
    let result = recover(&mut unit, &mut vault, &rules(), &vehicle, &BTreeSet::new());
    assert_eq!(error(result), Failure::Unsettled(Refusal::OtherSource));
    assert_eq!(vault.last_state(), Some(ChangeState::Intended));
}

#[test]
fn a_failing_store_or_connection_never_closes_the_change() {
    for step in ["open", "load", "mark"] {
        let (mut unit, mut vault) = open(ChangeState::Unknown);
        vault.fail = Some((step, 0, false));
        let text = error(try_recover(&mut unit, &mut vault, &rules())).to_string();
        assert!(text.contains(&format!("{step} failed")), "{text}");
        assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
    }
    for index in 0..8 {
        let (mut unit, mut vault) = open(ChangeState::Unknown);
        unit.fail_at = Some((index, When::After));
        assert!(try_recover(&mut unit, &mut vault, &rules()).is_err());
        assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
    }
}

#[test]
fn a_damaged_snapshot_keeps_the_change_open_until_a_good_copy_is_back() {
    for value in [LIGHTS_OFF, LIGHTS_ON] {
        let (mut unit, mut vault) = open(ChangeState::Intended);
        unit.set(LIGHTS, &value);
        let copy = vault.snapshots.remove("s1").unwrap();
        let text = error(try_recover(&mut unit, &mut vault, &rules())).to_string();
        for part in [
            "holds the",
            "could not be compared",
            "stays open",
            "good copy",
        ] {
            assert!(text.contains(part), "{text}");
        }
        assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
        assert_eq!(unit.calls, ["identify", "read 2100"]);

        vault.snapshots.insert("s1".into(), copy);
        assert!(try_recover(&mut unit, &mut vault, &rules()).is_ok());
        assert!(vault.open_change().unwrap().is_none());
    }
}

#[test]
fn a_damaged_snapshot_does_not_let_another_unit_answer() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    vault.snapshots.clear();
    unit.id.answers.insert(0xF18C, b"SERIAL-B".to_vec());
    assert_eq!(
        error(try_recover(&mut unit, &mut vault, &rules())),
        Failure::Unsettled(Refusal::OtherUnit)
    );
    assert_eq!(unit.calls, ["identify"]);
}

#[test]
fn recover_shows_fault_codes_that_came_since_the_snapshot() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    unit.set(LIGHTS, &LIGHTS_ON);
    unit.faults = FaultRead::Codes(BTreeSet::from([NEW_FAULT]));
    let outcome = try_recover(&mut unit, &mut vault, &rules())
        .unwrap()
        .unwrap();
    assert_eq!(outcome.new_faults, Some(vec![NEW_FAULT]));
    assert!(outcome.to_string().contains("B1003-00"));
}

#[test]
fn a_change_without_any_snapshot_left_is_closed_only_by_the_typed_phrase() {
    let (mut unit, mut vault) = open(ChangeState::Intended);
    let copy = vault.snapshots.remove("s1").unwrap();
    let looked = ended(try_recover(&mut unit, &mut vault, &rules()));
    let text = looked.to_string();
    assert!(text.contains("\"close zone 2100 as unknown\""), "{text}");

    for typed in ["", "yes", "close zone 2101 as unknown"] {
        let phrase = "close zone 2100 as unknown".to_owned();
        assert_eq!(
            close_unknown(&mut vault, &looked, typed),
            Err(Refusal::Phrase(phrase))
        );
    }
    let typed = closing_phrase(LIGHTS);
    // One copy is back: then the unit can answer, and nobody has to guess.
    vault.snapshots.insert("s1".into(), copy);
    let refused = close_unknown(&mut vault, &looked, &typed);
    assert_eq!(refused, Err(Refusal::NotLookedAt));
    vault.snapshots.clear();
    for step in ["open", "lost", "mark"] {
        vault.fail = Some((step, 0, false));
        assert!(close_unknown(&mut vault, &looked, &typed).is_err());
        vault.works_again();
    }
    assert_eq!(vault.last_state(), Some(ChangeState::Unknown));

    let done = close_unknown(&mut vault, &looked, &format!("{typed}\n"));
    assert_eq!(done, Ok(()));
    assert_eq!(vault.last_state(), Some(ChangeState::ClosedUnknown));
    let again = close_unknown(&mut vault, &looked, &typed);
    assert_eq!(again, Err(Refusal::NothingOpen));
    // It was never verified, so there is nothing to undo.
    let context = at(5010, "s2");
    assert_eq!(
        error(undo(&mut unit, &mut vault, &rules(), &context)),
        Refusal::NothingToUndo
    );
}
