//! What can happen the first time the program meets an adapter: words and frames that run together, bytes
//! that come behind a deadline, and errors behind the last answer. None of it may end in good news.

mod common;

use argamak::link::Transport;
use argamak::read;
use common::late::{Late, Times, count};
use common::{car, psa};
use serde_json::{Value, json};

const NONE: &str = "7E8 02 43 00 00 00 00 00 00";
const NONE_PENDING: &str = "7E8 02 47 00 00 00 00 00 00";
const NONE_PERMANENT: &str = "7E8 02 4A 00 00 00 00 00 00";
const P0171: &str = "7E8 04 43 01 01 71 00 00 00";
const LISTS: [&str; 3] = ["stored", "pending", "permanent"];

/// A car whose stored codes are these, and that has no others. It counts none beside its warning light.
fn with_stored(stored: &str) -> Late {
    let lists = [
        ("03", stored),
        ("07", NONE_PENDING),
        ("0A", NONE_PERMANENT),
        ("0101", "7E8 06 41 01 00 07 65 04 00"),
    ];
    Late::new(car(&lists))
}

fn dtc(link: Late) -> (Value, Times) {
    let sent = link.sent();
    let faults = read::faults(&psa(), Box::new(link)).unwrap();
    (serde_json::to_value(&faults).unwrap(), sent)
}

/// A full reading over these links, one after the other. Behind the last of them none can be made.
fn full(links: Vec<Late>) -> Value {
    let mut links = links.into_iter();
    let mut open = || match links.next() {
        Some(link) => Ok(Box::new(link) as Box<dyn Transport>),
        None => Err(REFUSED.to_owned()),
    };
    let full = read::full_read(&psa(), &[], &mut open, &mut |_| Ok(())).unwrap();
    serde_json::to_value(&full).unwrap()
}

const REFUSED: &str = "another adapter has that name";

/// The engine speed, five times.
fn rpm(link: Late) -> Value {
    let live = read::live(&psa(), Box::new(link), &["rpm".to_owned()], 5).unwrap();
    serde_json::to_value(&live).unwrap()
}

fn status(misbehave: &[(&str, &str)]) -> read::Status {
    read::status(&psa(), car(misbehave)).unwrap()
}

// ---- beside an answer of the adapter -----------------------------------------------------------------------

/// Also when the spaces, or the line end between the two, got lost.
#[test]
fn an_answer_of_the_car_beside_a_yes_is_kept_and_nothing_more_is_sent() {
    for beside in [
        "OK\r7E80443010171000000\r\r>",
        "7E80443010171000000\rOK\r\r>",
        "OK\r7E80443010171\r\r>",
        "OK7E8 04 43 01 01 71 00 00 00\r\r>",
        "OK7E80443010171000000\r\r>",
        "7E80443010171000000OK\r\r>",
    ] {
        let (faults, sent) = dtc(with_stored(NONE).answer("ATAT0", 1, beside));
        assert_eq!(faults["stored"]["ok"], false, "{beside:?}: {faults}");
        assert_eq!(
            faults["stored"]["seen_once"],
            json!(["P0171"]),
            "{beside:?}"
        );
        assert_eq!(count(&sent, "03"), 0, "{beside:?}");
    }
    // Without its first digit nobody can say what it is, but no adapter speaks like that.
    let damaged = "OK\rE80443010171000000\r\r>";
    let (faults, sent) = dtc(with_stored(NONE).answer("ATAT0", 1, damaged));
    assert_eq!(faults["stored"]["ok"], false, "{faults}");
    assert_eq!(count(&sent, "03"), 0);

    let state = status(&[("ATRV", "7E80443010171000000\r12.6V")]);
    assert!(state.voltage.is_none() && !state.car_answers);
}

/// The voltage beside it was understood, so it is no damage that could be anything.
#[test]
fn a_voltage_beside_an_answer_of_the_car_casts_no_doubt_on_other_lists() {
    let beside = "12.6V\r7E80443010171000000\r\r>";
    let first = with_stored(NONE).answer("ATRV", 1, beside);
    let lists = &full(vec![first, with_stored(NONE)])["faults"]["data"];
    assert_eq!(lists["stored"]["seen_once"], json!(["P0171"]), "{lists}");
    assert_eq!(lists["pending"]["ok"], true, "{lists}");
    assert_eq!(lists["permanent"]["ok"], true, "{lists}");
}

#[test]
fn words_of_an_adapter_are_no_frames() {
    // One that says more than it has to, and one whose voltage lost its end.
    for said in ["12.6V\rOK", "OK\r12.6V", "12.6V\rv1.5", "12"] {
        let state = status(&[("ATRV", said)]);
        assert!(state.car_answers, "{said:?}: {:?}", state.car_reason);
    }
}

#[test]
fn two_voltages_that_differ_are_none() {
    for said in ["12.6V\r10.8V", "10.8V\r12.6V", "12.6V\r2.6V"] {
        let state = status(&[("ATRV", said)]);
        assert_eq!(state.voltage, None, "{said:?}");
        let reason = state.voltage_reason.unwrap();
        assert!(reason.contains("different voltages"), "{reason}");
        assert!(state.car_answers, "the car is not the cause");
    }
    assert_eq!(status(&[("ATRV", "12.6V\r12.6V")]).voltage, Some(12.6));
}

// ---- behind a deadline ----------------------------------------------------------------------------------------

/// Its two parts are not put together: what can be read of them is told, and the list is not known.
#[test]
fn a_line_that_the_deadline_cut_leaves_the_list_unknown() {
    let link = with_stored(NONE).answer("03", 1, "7E8 06 43 02 01 71 0");
    let (faults, sent) = dtc(link.behind("03", 1, 5010, "4 20 00\r\r>"));
    let stored = &faults["stored"];
    assert_eq!(stored["ok"], false, "{faults}");
    assert_eq!(stored["codes"], json!(null), "{faults}");
    assert!(stored["seen_once"].to_string().contains("P0171"));
    assert_eq!(count(&sent, "07"), 0, "nothing is sent after it");
}

// ---- behind the last answer --------------------------------------------------------------------------------

#[test]
fn an_error_behind_the_last_answer_is_said_and_no_list_is_whole() {
    for (late, reason) in [
        ("CAN ERROR\r\r>", "CAN bus error"),
        ("NO DATA\r\r>", "NO DATA"),
        ("OK\r\r>", "nothing asked for"),
    ] {
        for stored in [NONE, P0171] {
            let (faults, sent) = dtc(with_stored(stored).behind("0A", 2, 100, late));
            assert_eq!(count(&sent, "0A"), 2);
            for list in LISTS {
                let list = &faults[list];
                assert_eq!(list["ok"], false, "{late:?}: {faults}");
                assert!(list["reason"].as_str().unwrap().contains(reason), "{list}");
                assert_ne!(list["codes"], json!([]), "{faults}");
            }
            if stored == P0171 {
                assert_eq!(faults["stored"]["codes"], json!(["P0171"]));
            }
        }
    }
    // Some adapters send one prompt too many, and that says nothing.
    let (faults, _) = dtc(with_stored(P0171).behind("0A", 2, 100, "\r\r>"));
    for list in LISTS {
        assert_eq!(faults[list]["ok"], true, "{faults}");
    }
}

/// A code that comes late is told as one, and only its own list is in doubt.
#[test]
fn a_code_behind_the_last_answer_does_not_spoil_the_other_lists() {
    let late = format!("{P0171}\r\r>");
    let (faults, _) = dtc(with_stored(NONE).behind("0A", 2, 100, &late));
    assert_eq!(faults["stored"]["seen_once"], json!(["P0171"]));
    assert_eq!(faults["pending"]["ok"], true, "{faults}");
    assert_eq!(faults["permanent"]["ok"], true, "{faults}");
}

/// What the adapter names counts, whatever a unit says beside it and whether or not it ends the connection.
#[test]
fn a_unit_that_speaks_too_does_not_hide_an_error_of_the_adapter() {
    for (late, reason) in [
        (format!("{NONE_PERMANENT}\rBUFFER FULL\r\r>"), "BUFFER FULL"),
        (format!("BUFFER FULL\r{NONE_PERMANENT}\r\r>"), "BUFFER FULL"),
        (format!("{P0171}\rCAN ERROR\r\r>"), "CAN bus error"),
        // An answer to a command, and none was sent.
        (format!("?\r{NONE_PERMANENT}\r\r>"), "nothing asked for"),
        (format!("{NONE_PERMANENT}\r?\r\r>"), "nothing asked for"),
    ] {
        let (faults, _) = dtc(with_stored(NONE).behind("0A", 2, 100, &late));
        for list in LISTS {
            assert_eq!(faults[list]["ok"], false, "{late:?}: {faults}");
            let said = faults[list]["reason"].as_str().unwrap();
            assert!(said.contains(reason), "{late:?}: {said}");
        }
    }
    // Also when every request failed for one and the same reason.
    let silent = [("03", "NO DATA"), ("07", "NO DATA"), ("0A", "NO DATA")];
    let silent = Late::new(car(&silent)).behind("0A", 2, 100, "CAN ERROR\r\r>");
    let (faults, _) = dtc(silent);
    for list in LISTS {
        let said = faults[list]["reason"].as_str().unwrap();
        assert!(
            said.contains("NO DATA") && said.contains("CAN bus error"),
            "{said}"
        );
    }
}

/// The error is found before the last list is asked for, and then no list is asked for any more.
#[test]
fn an_error_before_the_last_question_is_said() {
    let link = with_stored(NONE).answer("0A", 1, "NO DATA\r\r>");
    let late = format!("{NONE_PENDING}\r\r>CAN ERROR\r\r>");
    let (faults, sent) = dtc(link.answer("07", 2, &late));
    assert_eq!(count(&sent, "0A"), 1);
    let said = faults["permanent"]["reason"].as_str().unwrap();
    assert!(said.contains("CAN bus error"), "{faults}");
}

/// The value came whole, and the line beside it is why no other one was asked for.
#[test]
fn sampling_that_ended_early_is_not_complete() {
    let beside = "7E8 04 41 0C 1A F8 00 00 00\r7E9 03 41 0D 00 00 00 00 00\r\r>";
    let live = rpm(Late::new(car(&[])).answer("010C", 5, beside));
    assert!(live["notes"].to_string().contains("ended early"), "{live}");
    assert_eq!(live["complete"], false, "{live}");
}

#[test]
fn an_error_behind_the_last_value_is_said_and_the_values_stay() {
    let live = rpm(Late::new(car(&[])));
    assert_eq!(
        (&live["complete"], &live["notes"]),
        (&json!(true), &json!([]))
    );
    for late in [
        "CAN ERROR\r\r>",
        "7E8 02 4A 00 00 00 00 00 00\rBUFFER FULL\r\r>",
    ] {
        let live = rpm(Late::new(car(&[])).behind("010C", 5, 100, late));
        assert_eq!(live["readings"][0]["count"], 5, "{live}");
        assert_eq!(live["complete"], false, "{live}");
        let notes = live["notes"].to_string();
        assert!(notes.contains("behind the last answer"), "{live}");
    }
    // The report asks for every value once, this one last.
    let link = with_stored(NONE).behind("0142", 1, 100, "CAN ERROR\r\r>");
    let mut link = Some(Box::new(link) as Box<dyn Transport>);
    let mut open = || link.take().ok_or_else(|| REFUSED.to_owned());
    let report = read::test_report(&psa(), read::About::default(), &[], &mut open).unwrap();
    let failed = report.checks.iter().filter(|one| !one.answered);
    let failed: Vec<&str> = failed.map(|one| &one.detail[..]).collect();
    assert!(
        failed.iter().any(|why| why.contains("CAN bus error")),
        "{failed:?}"
    );
}

// ---- a connection that cannot be made again ------------------------------------------------------------------

#[test]
fn why_there_was_no_second_connection_is_said_beside_the_first_reason() {
    let stopped = with_stored(NONE).answer("0100", 1, "STOPPED\r\r>");
    let found = full(vec![stopped]);
    let said = found["adapter"]["reason"].as_str().unwrap();
    assert!(said.contains("STOPPED") && said.contains(REFUSED), "{said}");
    // The adapter did not even get as far as that.
    let mute = with_stored(NONE).answer("ATE0", 1, "STOPPED\r\r>");
    let found = full(vec![mute]);
    let said = found["adapter"]["reason"].as_str().unwrap();
    assert!(said.contains("STOPPED") && said.contains(REFUSED), "{said}");
}

/// Two readings do not settle the stored codes, and there is no connection for a third.
#[test]
fn why_there_was_no_third_reading_is_said() {
    let link = with_stored(NONE).answer("03", 2, "NO DATA\r\r>");
    let found = full(vec![link.behind("0A", 2, 100, "STOPPED\r\r>")]);
    let lists = &found["faults"]["data"];
    let said = lists["stored"]["reason"].as_str().unwrap();
    assert!(said.contains("STOPPED") && said.contains(REFUSED), "{said}");
    assert_eq!(lists["pending"]["ok"], true, "{lists}");
}
