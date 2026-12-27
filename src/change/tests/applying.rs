//! Apply: every check before the write, and every way the write can end.

use super::fake::*;
use crate::change::*;
use crate::store::*;
use std::collections::BTreeSet;

fn try_apply(
    unit: &mut FakeUnit,
    vault: &mut FakeVault,
    plan: &Plan,
    typed: &str,
) -> Result<Outcome, Failure> {
    apply(unit, vault, &rules(), &at(1010, "s2"), plan, typed)
}

fn ended(result: Result<Outcome, Failure>) -> Outcome {
    match error(result) {
        Failure::Ended(outcome) => *outcome,
        other => panic!("{other}"),
    }
}

/// Applies after `spoil` and checks that nothing was sent or recorded.
fn refused(spoil: impl FnOnce(&mut FakeUnit, &mut FakeVault, &mut Plan, &mut Context)) -> Refusal {
    let (mut unit, mut vault, mut plan, typed) = planned();
    let mut context = at(1010, "s2");
    spoil(&mut unit, &mut vault, &mut plan, &mut context);
    let journal = vault.journal.len();
    let result = apply(&mut unit, &mut vault, &rules(), &context, &plan, &typed);
    assert!(!unit.calls.iter().any(|c| c == "unlock") && unit.writes() == 0);
    assert_eq!(vault.journal.len(), journal);
    match error(result) {
        Failure::Refused(refusal) => refusal,
        other => panic!("{other}"),
    }
}

#[test]
fn a_good_change_is_written_once_and_verified() {
    let (mut unit, mut vault, plan, typed) = planned();
    let outcome = try_apply(&mut unit, &mut vault, &plan, &typed).unwrap();
    assert_eq!(outcome.state(), ChangeState::Verified);
    assert_eq!(vault.last_state(), Some(ChangeState::Verified));
    assert!(unit.holds(LIGHTS, &LIGHTS_ON));
    let after_identify = ["identify", "conditions"].map(str::to_owned);
    assert_eq!(unit.calls[..2], after_identify);
    assert_eq!(
        unit.calls[15..20],
        [
            "conditions",
            "conditions",
            "unlock",
            "write 2100",
            "read 2100"
        ]
        .map(str::to_owned)
    );
    assert_eq!(unit.calls[14], "faults");
    assert_eq!(unit.calls[25], "faults");
    assert_eq!(unit.calls.len(), 26);
    assert_eq!(vault.journal[0].0.snapshot, "s2");
    assert_eq!(
        outcome.to_string(),
        "The unit accepted the new value. Zone 2100 holds the new value. No new fault codes. The change is verified: the \
         new value is stored and was read back. The car may act on it only after the unit has restarted: switch the \
         ignition off, lock the car and wait a few minutes. Undo can plan the way back; counters and history in the \
         unit cannot be undone."
    );
}

#[test]
fn a_second_change_waits_until_the_open_one_is_settled() {
    let refusal = refused(|_, vault, plan, _| {
        vault.journal.push((plan.clone(), ChangeState::Intended));
    });
    assert_eq!(refusal, Refusal::OpenChange(LIGHTS));
}

#[test]
fn the_exact_phrase_is_needed() {
    for typed in [
        "",
        "yes",
        "change zone 2100 welcome light to off",
        "change zone 2101 welcome light to on",
        "change zone 2100 to on",
    ] {
        let (mut unit, mut vault, plan, _) = planned();
        let result = try_apply(&mut unit, &mut vault, &plan, typed);
        assert_eq!(
            error(result),
            Refusal::Phrase("change zone 2100 welcome light to on".into()).into()
        );
        assert!(unit.calls.is_empty() && vault.journal.is_empty());
    }
    let (mut unit, mut vault, plan, typed) = planned();
    assert!(try_apply(&mut unit, &mut vault, &plan, &format!("{typed}\n")).is_ok());
}

#[test]
fn a_plan_is_valid_from_its_creation_until_it_expires() {
    for now in [999, 1000 + PLAN_SECONDS] {
        assert_eq!(
            refused(|_, _, _, context| context.now = now),
            Refusal::Expired
        );
    }
}

#[test]
fn an_edited_plan_is_refused() {
    let edits: [fn(&mut Plan); 6] = [
        |plan| plan.simulated = false,
        |plan| plan.new = vec![0x9F, 0xFF],
        |plan| plan.old = vec![0x8F, 0xFF],
        |plan| plan.old_choice = "on".into(),
        |plan| plan.expires_at += 1,
        |plan| plan.created_at += 1,
    ];
    for edit in edits {
        assert_eq!(refused(|_, _, plan, _| edit(plan)), Refusal::AlteredPlan);
    }
    let (mut unit, mut vault, mut plan, _) = planned();
    plan.zone = AIRBAG;
    let typed = phrase(&plan);
    assert_eq!(
        error(try_apply(&mut unit, &mut vault, &plan, &typed)),
        Refusal::Denied(AIRBAG).into()
    );
}

#[test]
fn another_unit_module_or_source_is_refused() {
    assert_eq!(
        refused(|unit, _, _, _| {
            unit.id.answers.insert(0xF18C, b"SERIAL-B".to_vec());
        }),
        Refusal::OtherUnit
    );
    assert_eq!(
        refused(|unit, _, _, _| unit.id.module = "radio".into()),
        Refusal::OtherModule
    );
    assert_eq!(
        refused(|_, _, _, context| context.simulated = false),
        Refusal::OtherSource
    );
    assert_eq!(
        refused(|_, _, plan, _| {
            plan.unit.answers.insert(0xF18C, b"SERIAL-B".to_vec());
        }),
        Refusal::OtherUnit
    );
}

#[test]
fn a_target_that_changed_since_the_plan_is_refused_but_another_zone_is_not() {
    assert_eq!(
        refused(|unit, _, _, _| unit.set(LIGHTS, &[0x8F, 0x02])),
        Refusal::ChangedSince(LIGHTS)
    );
    let (mut unit, mut vault, plan, typed) = planned();
    unit.set(WINDOWS, &[0x01, 0x22]);
    assert!(try_apply(&mut unit, &mut vault, &plan, &typed).is_ok());
}

#[test]
fn a_change_is_not_started_without_good_conditions() {
    let volts = |millivolts| Conditions {
        millivolts,
        ..good_conditions()
    };
    let cases = [
        (vec![volts(None)], "voltage could not be read"),
        (vec![volts(Some(11_999))], "11999 mV"),
        (vec![volts(Some(15_001))], "15001 mV"),
        (
            vec![
                volts(Some(12_600)),
                volts(Some(12_600)),
                volts(Some(11_900)),
            ],
            "11900 mV",
        ),
        (
            vec![
                volts(Some(12_600)),
                volts(Some(12_600)),
                volts(Some(12_299)),
            ],
            "not stable",
        ),
        (vec![volts(Some(12_901)), volts(Some(12_600))], "not stable"),
        (
            vec![Conditions {
                speed_kmh: None,
                ..good_conditions()
            }],
            "speed could not be read",
        ),
        (
            vec![Conditions {
                speed_kmh: Some(1),
                ..good_conditions()
            }],
            "moving",
        ),
        (
            vec![Conditions {
                engine_rpm: None,
                ..good_conditions()
            }],
            "engine speed could not be read",
        ),
        (
            vec![
                good_conditions(),
                good_conditions(),
                Conditions {
                    engine_rpm: Some(800),
                    ..good_conditions()
                },
            ],
            "engine is running",
        ),
    ];
    for (conditions, expected) in cases {
        let refusal = refused(|unit, _, _, _| unit.conditions = conditions);
        assert!(matches!(refusal, Refusal::Conditions(_)));
        assert!(refusal.to_string().contains(expected), "{refusal}");
    }
    for edge in [12_000, 12_300, 15_000] {
        let (mut unit, mut vault, plan, typed) = planned();
        unit.conditions = vec![volts(Some(edge))];
        assert!(try_apply(&mut unit, &mut vault, &plan, &typed).is_ok());
    }
}

/// Step, when it breaks, journal state after it, writes sent, part of the message.
type Row = (
    &'static str,
    usize,
    When,
    Option<ChangeState>,
    usize,
    &'static str,
);

#[test]
fn a_lost_connection_at_each_named_step() {
    use ChangeState::Unknown;
    use When::{After, Before, During};
    let nothing = "nothing was written";
    let open = "outcome is unknown and the change stays open";
    let mut rows: Vec<Row> = vec![
        ("identify", 0, Before, None, 0, nothing),
        ("conditions", 0, Before, None, 0, nothing),
        ("read 2100", 0, Before, None, 0, nothing),
        ("read F190", 1, After, None, 0, nothing),
        ("faults", 0, After, None, 0, nothing),
        ("conditions", 2, After, None, 0, nothing),
    ];
    for when in [Before, During, After] {
        rows.push(("unlock", 0, when, Some(Unknown), 0, "value was not sent"));
        rows.push(("write 2100", 0, when, Some(Unknown), 1, "may or may not"));
        rows.push((
            "read 2100",
            2,
            when,
            Some(Unknown),
            1,
            "could not be read back",
        ));
        rows.push(("read F190", 2, when, Some(Unknown), 1, "Not everything"));
        rows.push(("faults", 1, when, Some(Unknown), 1, "Not everything"));
        rows.push(("read F190", 2, when, Some(Unknown), 1, open));
    }
    let (mut clean, mut vault, plan, typed) = planned();
    try_apply(&mut clean, &mut vault, &plan, &typed).unwrap();
    for (step, nth, when, journal, writes, message) in rows {
        let index = clean
            .calls
            .iter()
            .enumerate()
            .filter(|(_, call)| *call == step)
            .nth(nth)
            .unwrap()
            .0;
        let (mut unit, mut vault, plan, typed) = planned();
        unit.fail_at = Some((index, when));
        let text = error(try_apply(&mut unit, &mut vault, &plan, &typed)).to_string();
        let row = format!("{step} #{nth} {when:?}: {text}");
        assert_eq!(vault.last_state(), journal, "{row}");
        assert_eq!(unit.writes(), writes, "{row}");
        assert!(text.contains(message), "{row}");
    }
}

/// Breaks or kills at every single call, then starts again: the engine must settle on what the unit really holds.
#[test]
fn after_a_break_or_a_crash_anywhere_recover_tells_the_truth() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for index in 0..26 {
        for when in [
            When::Before,
            When::During,
            When::After,
            When::KilledBefore,
            When::KilledAfter,
        ] {
            let (mut unit, mut vault, plan, typed) = planned();
            unit.fail_at = Some((index, when));
            let result = catch_unwind(AssertUnwindSafe(|| {
                try_apply(&mut unit, &mut vault, &plan, &typed)
            }));
            assert!(!matches!(result, Ok(Ok(_))), "call {index} {when:?}");
            assert!(unit.writes() <= 1);
            let started = vault.last_state().is_some();
            assert_eq!(started, index >= 17, "call {index} {when:?}");

            unit.reconnect();
            let recovered = recover(
                &mut unit,
                &mut vault,
                &rules(),
                &at(2000, "unused"),
                &BTreeSet::new(),
            );
            assert_eq!(unit.writes(), 0);
            if !started {
                assert_eq!(recovered, Ok(None));
                continue;
            }
            let expected = if unit.holds(LIGHTS, &LIGHTS_ON) {
                ChangeState::Verified
            } else if unit.holds(LIGHTS, &LIGHTS_OFF) {
                ChangeState::NotChanged
            } else {
                assert!(matches!(recovered, Err(Failure::Ended(_))));
                ChangeState::Unknown
            };
            assert_eq!(vault.last_state(), Some(expected), "call {index} {when:?}");
        }
    }
}

#[test]
fn a_store_that_fails_before_the_write_stops_everything() {
    for (step, nth) in [
        ("open", 0),
        ("load", 0),
        ("save", 0),
        ("load", 1),
        ("begin", 0),
    ] {
        let refusal = refused(|_, vault, _, _| vault.fail = Some((step, nth, false)));
        assert_eq!(
            refusal,
            Refusal::Vault(VaultError(format!("{step} failed")))
        );
    }
    assert_eq!(
        refused(|_, vault, _, _| vault.spoils = true),
        Refusal::SnapshotNotKept
    );
    assert!(matches!(
        refused(|_, _, _, context| context.snapshot_name = "s1".into()),
        Refusal::Vault(_)
    ));
}

#[test]
fn a_journal_entry_that_reports_failure_but_exists_blocks_until_recovered() {
    let (mut unit, mut vault, plan, typed) = planned();
    vault.fail = Some(("begin", 0, true));
    let failure = error(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert!(matches!(failure, Failure::Refused(Refusal::Vault(_))));
    assert_eq!(unit.writes(), 0);
    assert_eq!(vault.last_state(), Some(ChangeState::Intended));
    let outcome = recover(
        &mut unit,
        &mut vault,
        &rules(),
        &at(1020, "unused"),
        &BTreeSet::new(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(outcome.state(), ChangeState::NotChanged);
}

#[test]
fn a_result_that_cannot_be_recorded_is_not_a_success() {
    let (mut unit, mut vault, plan, typed) = planned();
    vault.fail = Some(("mark", 0, false));
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert_eq!(outcome.state(), ChangeState::Verified);
    assert_eq!(outcome.unrecorded, Some(VaultError("mark failed".into())));
    assert!(outcome.to_string().contains("holds the new value"));
    assert!(outcome.to_string().contains("could not be recorded"));
    assert!(!outcome.to_string().contains("verified"));
    assert_eq!(vault.last_state(), Some(ChangeState::Intended));
    assert_eq!(unit.writes(), 1);

    vault.works_again();
    recover(
        &mut unit,
        &mut vault,
        &rules(),
        &at(1020, "unused"),
        &BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(vault.last_state(), Some(ChangeState::Verified));

    // The mark reached one of the two copies: the change is settled, and nobody is sent to recover.
    let (mut unit, mut vault, plan, typed) = planned();
    vault.fail = Some(("mark", 0, true));
    let text = ended(try_apply(&mut unit, &mut vault, &plan, &typed)).to_string();
    assert!(
        text.contains("one copy") && !text.contains("still open"),
        "{text}"
    );

    // The unknown outcome cannot be recorded either.
    let (mut unit, mut vault, plan, typed) = planned();
    vault.fail = Some(("mark", 0, false));
    unit.on_write = OnWrite::StoreOther;
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert_eq!(outcome.state(), ChangeState::Unknown);
    assert_eq!(vault.last_state(), Some(ChangeState::Intended));
}

#[test]
fn the_read_back_decides_whatever_the_unit_answered() {
    use ChangeState::{NotChanged, Unknown, Verified};
    let cases = [
        (
            OnWrite::Refuse,
            NotChanged,
            "refused the new value (code 33: ",
        ),
        (OnWrite::Ignore, NotChanged, "was not changed"),
        (OnWrite::StoreOther, Unknown, "neither the old nor the new"),
        (OnWrite::Disappear, Unknown, "could not be read back"),
        (
            OnWrite::AlsoChange(WINDOWS),
            Unknown,
            "Unexpected change in zone 2101",
        ),
        (OnWrite::RefuseButStore, Verified, "verified"),
    ];
    for (on_write, expected, message) in cases {
        let (mut unit, mut vault, plan, typed) = planned();
        unit.on_write = on_write;
        let result = try_apply(&mut unit, &mut vault, &plan, &typed);
        assert_eq!(result.is_ok(), expected == Verified);
        let outcome = result.unwrap_or_else(|failure| ended(Err(failure)));
        assert_eq!(outcome.state(), expected, "{outcome}");
        assert!(outcome.to_string().contains(message), "{outcome}");
        assert_eq!(vault.last_state(), Some(expected));
        assert_eq!(unit.writes(), 1);
    }
}

#[test]
fn a_refused_unlock_is_tried_once_and_proven_by_reading() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.unlock = WriteAnswer::Refused { code: 0x35 };
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert_eq!(outcome.sent, Sent::UnlockRefused { code: 0x35 });
    assert!(
        outcome.to_string().contains("code 35: the key"),
        "{outcome}"
    );
    assert_eq!(vault.last_state(), Some(ChangeState::NotChanged));
    assert_eq!(unit.calls.iter().filter(|c| *c == "unlock").count(), 1);
    assert_eq!(unit.writes(), 0);
}

#[test]
fn a_listed_clock_is_reported_apart_but_only_for_a_new_value() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.ticking.insert(CLOCK);
    let outcome = try_apply(&mut unit, &mut vault, &plan, &typed).unwrap();
    assert_eq!((outcome.changed, outcome.volatile), (vec![], vec![CLOCK]));

    let (mut unit, mut vault, plan, typed) = planned();
    // The write also makes the clock one byte shorter: no counter does that.
    unit.set(CLOCK, &[1, 2, 3]);
    unit.on_write = OnWrite::AlsoChange(CLOCK);
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert_eq!((outcome.changed, outcome.volatile), (vec![CLOCK], vec![]));
}

#[test]
fn messages_show_no_identity_and_no_zone_bytes() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.on_write = OnWrite::AlsoChange(VIN);
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    let text = format!("{outcome} {outcome:?}");
    assert!(text.contains("F190"));
    assert!(!text.contains("SECRET") && !text.contains("SERIAL") && !text.contains("119"));
}

#[test]
fn a_new_fault_code_is_shown_with_the_way_back() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.on_write = OnWrite::StoreWithFault;
    let outcome = try_apply(&mut unit, &mut vault, &plan, &typed).unwrap();
    assert_eq!(outcome.new_faults, Some(vec![NEW_FAULT]));
    assert_eq!(outcome.state(), ChangeState::Verified);
    let text = outcome.to_string();
    assert!(text.contains("New fault codes: B1003-00."), "{text}");
    assert!(text.contains("undo"), "{text}");
    assert!(!text.contains("P0171"), "{text}");
}

#[test]
fn fault_codes_that_cannot_be_compared_are_never_reported_as_none() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.faults = FaultList {
        doubt: Some("refused".into()),
        ..FaultList::default()
    };
    let outcome = try_apply(&mut unit, &mut vault, &plan, &typed).unwrap();
    assert_eq!(outcome.new_faults, None);
    let text = outcome.to_string();
    assert!(text.contains("fault codes could not be compared"), "{text}");
    assert!(!text.contains("No new fault codes"), "{text}");
}

#[test]
fn a_refusal_code_comes_with_words() {
    let words = [
        (0x22, "ignition is on"),
        (0x31, "this value"),
        (0x33, "access"),
        (0x35, "key"),
        (0x36, "too many"),
        (0x37, "wait"),
    ];
    for (code, expected) in words {
        let (mut unit, mut vault, plan, typed) = planned();
        unit.unlock = WriteAnswer::Refused { code };
        let text = ended(try_apply(&mut unit, &mut vault, &plan, &typed)).to_string();
        let start = format!("The unit refused to unlock (code {code:02X}: ");
        assert!(text.starts_with(&start), "{text}");
        assert!(text.contains(expected), "{text}");
        assert_eq!(unit.calls.iter().filter(|c| *c == "unlock").count(), 1);
    }
    let (mut unit, mut vault, plan, typed) = planned();
    unit.unlock = WriteAnswer::Refused { code: 0x99 };
    let text = ended(try_apply(&mut unit, &mut vault, &plan, &typed)).to_string();
    assert!(text.contains("(code 99);"), "{text}");
}

#[test]
fn the_limits_name_what_no_snapshot_brings_back() {
    for part in ["no longer answers", "Counters and history cannot be undone"] {
        assert!(LIMITS.contains(part));
    }
}

#[test]
fn a_zone_that_falls_silent_after_the_write_is_an_unexpected_change() {
    let (mut unit, mut vault, plan, typed) = planned();
    unit.on_write = OnWrite::Silence(WINDOWS);
    let outcome = ended(try_apply(&mut unit, &mut vault, &plan, &typed));
    assert_eq!(outcome.changed, [WINDOWS]);
    assert_eq!(vault.last_state(), Some(ChangeState::Unknown));
}
