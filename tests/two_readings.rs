//! A list of fault codes, empty or not, is believed only when two separate readings gave the same. A code
//! that came in one of them only is shown as that, and the list then counts as not known.

mod common;

use argamak::common::Source;
use argamak::link::sim::Simulator;
use argamak::link::{Line, Transport};
use argamak::read::{self, Faults};
use common::late::{Late, Times, count, when};
use common::{car, config, logged, psa, times};
use serde::Serialize;
use serde_json::{Value, json};
use std::io;
use std::time::Duration;

const NONE: &str = "7E8 02 43 00 00 00 00 00 00";
const P0171: &str = "7E8 04 43 01 01 71 00 00 00";
const NONE_PENDING: &str = "7E8 02 47 00 00 00 00 00 00";
const NONE_PERMANENT: &str = "7E8 02 4A 00 00 00 00 00 00";
const LIST: &str = "190209";

fn end(text: &str) -> String {
    format!("{text}\r\r>")
}

fn value(found: &impl Serialize) -> Value {
    serde_json::to_value(found).unwrap()
}

/// The car has no code at all, as long as nothing else is said.
fn clean() -> Late {
    Late::new(car(&[
        ("03", NONE),
        ("07", NONE_PENDING),
        ("0A", NONE_PERMANENT),
    ]))
}

fn dtc(car: Late) -> (Faults, Times) {
    let sent = car.sent();
    (read::faults(&psa(), Box::new(car)).unwrap(), sent)
}

/// The list is not known, and the code that came once is shown as that.
fn assert_seen_once(list: &Value, code: &str) {
    assert_eq!(list["ok"], false, "{list}");
    assert_eq!(list["seen_once"], json!([code]), "{list}");
    assert!(list["codes"].is_null(), "{list}");
    let reason = list["reason"].as_str().unwrap();
    assert!(
        !reason.contains(code),
        "the reason goes into a report: {reason}"
    );
}

// ---- the whole car ------------------------------------------------------------------------------

#[test]
fn a_list_is_read_twice_and_never_twice_in_a_row() {
    let (faults, sent) = dtc(clean());
    let faults = value(&faults);
    for list in ["stored", "pending", "permanent"] {
        assert_eq!(faults[list]["ok"], true, "{faults}");
        assert_eq!(faults[list]["codes"], json!([]), "{faults}");
        assert_eq!(faults[list]["readings"], 2, "{faults}");
    }
    let lists: Vec<String> = sent
        .lock()
        .unwrap()
        .iter()
        .map(|(_, line)| line.clone())
        .collect();
    let lists: Vec<&str> = lists
        .iter()
        .map(|l| &l[..])
        .filter(|l| ["03", "07", "0A"].contains(l))
        .collect();
    assert_eq!(lists, ["03", "07", "0A", "03", "07", "0A"]);
    // A pause between the two rounds, in which nothing may come, behind an answer that takes a second.
    assert!(when(&sent, "03")[1] - when(&sent, "0A")[0] >= Duration::from_millis(2900));
}

#[test]
fn a_code_in_one_of_two_readings_is_asked_for_a_third_time_and_never_dropped() {
    // Twice the code: it is there. The first reading, without it, was the wrong one.
    let (faults, sent) = dtc(clean()
        .answer("03", 2, &end(P0171))
        .answer("03", 3, &end(P0171)));
    let stored = value(&faults.stored);
    assert_eq!(
        (&stored["ok"], &stored["codes"]),
        (&json!(true), &json!(["P0171"]))
    );
    assert_eq!(count(&sent, "03"), 3);
    assert_eq!(count(&sent, "07"), 2, "the other lists were settled");

    // Once the code, twice nothing: nobody knows, whichever reading it was.
    for nth in 1..=2 {
        let (faults, sent) = dtc(clean().answer("03", nth, &end(P0171)));
        assert_seen_once(&value(&faults.stored), "P0171");
        assert!(faults.pending.ok && faults.permanent.ok);
        assert_eq!(count(&sent, "03"), 3, "there is no fourth");
    }
    // Three readings, three lists.
    let two = "7E8 06 43 02 01 71 04 20 00";
    let (faults, _) = dtc(clean()
        .answer("03", 1, &end(P0171))
        .answer("03", 2, &end(two)));
    let stored = value(&faults.stored);
    assert_eq!(stored["ok"], false);
    assert_eq!(
        stored["codes"],
        json!(["P0171"]),
        "two readings had it: {stored}"
    );
    assert_eq!(stored["seen_once"], json!(["P0420"]), "{stored}");
}

#[test]
fn each_unit_needs_its_own_two_readings() {
    let units = (
        "0100",
        "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 00 00",
    );
    let both = |first: &str, second: &str| format!("{first}\r{second}");
    let gearbox = |code: bool| match code {
        true => "7E9 04 43 01 07 00 00 00 00",
        false => "7E9 02 43 00 00 00 00 00 00",
    };
    let base = || {
        Late::new(car(&[
            units,
            ("03", &both(P0171, gearbox(false))),
            ("07", &both(NONE_PENDING, "7E9 02 47 00 00 00 00 00 00")),
            ("0A", &both(NONE_PERMANENT, "7E9 02 4A 00 00 00 00 00 00")),
        ]))
    };
    let (faults, _) = dtc(base());
    assert!(faults.stored.ok && faults.stored.codes.unwrap() == ["P0171"]);
    let (faults, _) = dtc(base().answer("03", 2, &end(&both(P0171, gearbox(true)))));
    let stored = value(&faults.stored);
    assert_eq!(stored["codes"], json!(["P0171"]), "{stored}");
    assert_eq!(stored["seen_once"], json!(["P0700"]), "{stored}");
    let reason = stored["reason"].as_str().unwrap();
    assert!(
        reason.contains("7E9") && !reason.contains("7E8"),
        "{reason}"
    );
}

/// The second answer of the engine unit has a code that the first one did not have. The gearbox alone
/// was the reason to ask again.
#[test]
fn a_second_reading_never_loses_to_the_first() {
    let first = "7E8 02 43 00 00 00 00 00 00\r7E9 02 43 00";
    let then = "7E8 04 43 01 01 71 00 00 00\r7E9 02 43 00";
    let mut car = car(&[("03", then)]);
    car.answer_first("03", first);
    let stored = value(&read::faults(&psa(), car).unwrap().stored);
    assert_eq!(stored["codes"], json!(["P0171"]), "{stored}");
}

/// Two equal answers to the first question lost the same byte, and then a list loses one.
#[test]
fn a_damaged_list_is_not_believed_because_an_earlier_answer_was_short_too() {
    let short = ("0100", "7E8 06 41 00 9E 3E 80 01");
    let damaged = end("7E8 06 43 02 71 04 20 00");
    let whole = ("03", "7E8 06 43 02 01 71 04 20 00");
    for nth in 1..=2 {
        let (faults, _) = dtc(Late::new(car(&[short, whole])).answer("03", nth, &damaged));
        let stored = value(&faults.stored);
        let sure = stored["codes"].to_string();
        assert!(
            !sure.contains("C3104") && !sure.contains("P2000"),
            "{stored}"
        );
        assert!(sure.contains("P0171") && sure.contains("P0420"), "{stored}");
    }
}

#[test]
fn an_answer_that_comes_two_questions_late_is_not_lost() {
    for (command, nth) in [("0A", 1), ("0A", 2), ("07", 2)] {
        let own = if command == "0A" {
            NONE_PERMANENT
        } else {
            NONE_PENDING
        };
        for text in [
            P0171.to_owned(),
            format!("{P0171}\r{own}"),
            format!("{own}\r{P0171}"),
        ] {
            let (faults, _) = dtc(clean().answer(command, nth, &end(&text)));
            assert_seen_once(&value(&faults.stored), "P0171");
        }
    }
}

#[test]
fn what_the_adapter_says_does_not_hide_an_answer_beside_it() {
    for word in ["STOPPED", "BUS ERROR", "NO DATA", "BUFFER FULL", "?"] {
        for nth in 1..=2 {
            let text = end(&format!("{P0171}\r{word}"));
            let (faults, _) = dtc(clean().answer("07", nth, &text));
            assert_seen_once(&value(&faults.stored), "P0171");
        }
    }
}

/// Bluetooth delivers in pieces, and the last ones after the prompt.
#[test]
fn pieces_that_come_after_the_last_prompt_are_waited_for() {
    for nth in 1..=2 {
        let first = format!("{NONE_PERMANENT}\r\r>7E");
        for late in [20, 200] {
            let car = clean().answer("0A", nth, &first);
            let (faults, _) = dtc(car.behind("0A", nth, late, "8 04 4A 01 01 71 00 00 00\r\r>"));
            assert_seen_once(&value(&faults.permanent), "P0171");
        }
        // Half a frame, of which nobody can say what it was, is not nothing.
        for half in [
            "7E",
            "7E8 10 08",
            "7E8 21 04 20 00 00 00 00 00",
            "7E8 10 08 4A 03 01 71 03 00",
        ] {
            let text = format!("{NONE_PERMANENT}\r\r>{half}");
            let (faults, _) = dtc(clean().answer("0A", nth, &text));
            assert!(
                !faults.permanent.ok,
                "{nth} {half}: {}",
                value(&faults.permanent)
            );
        }
    }
}

/// The unit answers "no codes" at once and gives the truth later, or the adapter stops waiting before the
/// unit answers. Whenever that is, nothing says "no codes".
#[test]
fn a_late_answer_never_makes_no_codes_of_a_code() {
    let lists = [
        ("03", P0171, "stored"),
        ("07", "7E8 04 47 01 01 71 00 00 00", "pending"),
        ("0A", "7E8 04 4A 01 01 71 00 00 00", "permanent"),
    ];
    let (mut tried, mut alone) = (0, 0);
    for (command, truth, list) in lists {
        for late in (0..8000).step_by(100) {
            for nth in 1..=2 {
                let (faults, sent) = dtc(clean().behind(command, nth, late, &end(truth)));
                // It cannot be heard any more when the command is over.
                let came = when(&sent, command)[nth - 1] + Duration::from_millis(late);
                if came < sent.lock().unwrap().last().unwrap().0 + Duration::from_millis(400) {
                    assert_seen_once(&value(&faults)[list], "P0171");
                    tried += 1;
                }
                // No other answer has the code: without the late one it is lost.
                let car = clean().answer(command, nth, &end("NO DATA"));
                let (faults, sent) = dtc(car.behind(command, nth, late, &end(truth)));
                let found = &value(&faults)[list];
                let came = when(&sent, command)[nth - 1] + Duration::from_millis(late);
                if came < sent.lock().unwrap().last().unwrap().0 + Duration::from_millis(400) {
                    assert_ne!(found["codes"], json!([]), "{command} {nth} {late}: {found}");
                    assert_eq!(found["ok"], false, "{command} {nth} {late}: {found}");
                    let shown = found.to_string();
                    assert!(shown.contains("P0171"), "{command} {nth} {late}: {found}");
                    alone += 1;
                }
            }
        }
    }
    assert!(alone > 150, "{alone}");
    assert!(tried > 150, "{tried}");
}

/// Both readings were empty, so none of them had the code that came after them.
#[test]
fn a_code_that_came_out_of_turn_is_not_said_to_be_in_a_reading() {
    let faults = dtc(clean().behind("0A", 2, 100, &end(P0171))).0;
    let late = Late::new(car(&[(LIST, &none("652"))])).behind(LIST, 2, 100, &end(&b1003("652")));
    for list in [value(&faults.stored), module("bsi", late).unwrap()] {
        assert_eq!((&list["ok"], &list["readings"]), (&json!(false), &json!(2)));
        assert_eq!(list["seen_once"].as_array().unwrap().len(), 1, "{list}");
        let reason = list["reason"].as_str().unwrap();
        assert!(reason.contains("does not fit its readings"), "{reason}");
        assert!(!reason.contains("only one of"), "{reason}");
    }
}

#[test]
fn only_a_reading_that_has_all_codes_is_said_to_have_them() {
    let reason = |first: &str, second: &str| {
        let two = clean().answer("03", 1, &end(first));
        let two = two
            .answer("03", 2, &end(second))
            .answer("03", 3, &end(first));
        let list = value(&dtc(two).0.stored);
        assert_eq!((&list["ok"], &list["readings"]), (&json!(false), &json!(3)));
        list["reason"].as_str().unwrap().to_owned()
    };
    let both = "7E8 06 43 02 01 71 04 20 00";
    let all = "only one of 3 readings has all codes";
    let found = reason(P0171, both);
    assert!(found.contains(all), "{found}");
    let found = reason(P0171, "7E8 04 43 01 04 20 00 00 00");
    assert!(!found.contains(all), "{found}");
    assert!(
        found.contains("one of 3 readings has other codes"),
        "{found}"
    );
}

/// The connection ends in the pause, and the second reading is never sent.
#[test]
fn the_reason_counts_the_readings_as_the_result_does() {
    let link = Late::new(car(&[(LIST, &b1003("644"))])).behind(LIST, 1, 100, &end("STOPPED"));
    let list = module("airbag", link).unwrap();
    assert_eq!(list["readings"], 1, "{list}");
    let reason = list["reason"].as_str().unwrap();
    assert!(reason.contains("the only reading gave a list"), "{reason}");
    assert!(!reason.contains("2 readings"), "{reason}");
}

#[test]
fn a_connection_that_ends_after_one_round_gives_no_list() {
    let (faults, sent) = dtc(Late::new(car(&[])).answer("0A", 1, &end("STOPPED")));
    let faults = value(&faults);
    assert_seen_once(&faults["stored"], "P0171");
    assert_eq!(faults["stored"]["readings"], 1);
    assert!(faults["pending"]["codes"].is_null(), "{faults}");
    assert_eq!(faults["pending"]["ok"], false);
    assert_eq!(count(&sent, "03"), 1);
}

#[test]
fn a_silent_or_refused_list_is_not_asked_for_a_third_time() {
    for answer in ["NO DATA", "7E8 03 7F 0A 11 00 00 00 00"] {
        let (car, log) = logged(&[("0A", answer)]);
        let faults = read::faults(&psa(), car).unwrap();
        assert!(faults.stored.ok && !faults.permanent.ok);
        assert_eq!(times(&log, "0A"), 2, "{answer}");
    }
}

// ---- one module -----------------------------------------------------------------------------------

/// A module that is for safety, and one that is not.
const AIRBAG: (&str, &str) = ("airbag", "644");
const BODY: (&str, &str) = ("bsi", "652");

fn module(name: &str, car: impl Transport + 'static) -> Result<Value, String> {
    read::module_faults(&psa(), Box::new(car), name).map(|found| value(&found))
}

fn none(id: &str) -> String {
    format!("{id} 03 59 02 FF 00 00 00 00")
}

fn b1003(id: &str) -> String {
    format!("{id} 07 59 02 FF 90 03 55 08")
}

fn codes(list: &Value) -> Vec<&str> {
    let codes = list.as_array().into_iter().flatten();
    codes.map(|one| one["code"].as_str().unwrap()).collect()
}

#[test]
fn a_safety_module_is_asked_twice_with_a_pause_and_never_a_third_time() {
    let (name, id) = AIRBAG;
    for (first, second, whole, once) in [
        (none(id), none(id), true, vec![]),
        (none(id), b1003(id), false, vec!["B1003-55"]),
        (b1003(id), none(id), false, vec!["B1003-55"]),
        // damaged: the second reading is worth having, and proves nothing alone
        (
            format!("{id} 10 0B 59 02 FF 90 03 55"),
            b1003(id),
            false,
            vec!["B1003-55"],
        ),
        (format!("{id} 07 59 02 FF 90 03 5"), none(id), false, vec![]),
    ] {
        let link = Late::new(car(&[]));
        let link = link
            .answer(LIST, 1, &end(&first))
            .answer(LIST, 2, &end(&second));
        let sent = link.sent();
        let found = module(name, link).unwrap();
        assert_eq!(found["ok"], whole, "{first}: {found}");
        assert_eq!(codes(&found["seen_once"]), once, "{found}");
        assert_eq!(found["codes"].is_null(), !whole, "{found}");
        let asked = when(&sent, LIST);
        assert_eq!(asked.len(), 2, "{first}");
        assert!(
            asked[1] - asked[0] >= Duration::from_millis(2900),
            "{asked:?}"
        );
        assert_eq!(count(&sent, "1003"), 0);
    }
}

#[test]
fn a_safety_module_is_asked_again_only_after_a_reply() {
    let (name, id) = AIRBAG;
    for first in [
        format!("{id} 03 7F 19 11 00 00 00 00"),
        format!("{id} 03 7F 19 21 00 00 00 00"),
        format!("{id} 03 7F 19 21 00 00 00 00\r{}", none(id)),
        format!("{id} 03 7F 19 78 00 00 00 00"),
        "NO DATA".into(),
        "BUS ERROR".into(),
        "CAN ERROR".into(),
        "STOPPED".into(),
        String::new(),
    ] {
        let link = Late::new(car(&[])).answer(LIST, 1, &end(&first));
        let sent = link.sent();
        let found = module(name, link);
        assert!(
            found.is_err() || found.is_ok_and(|f| f["ok"] == false),
            "{first}"
        );
        assert_eq!(count(&sent, LIST), 1, "{first}");
    }
    let silent = Late::new(car(&[])).answer(LIST, 1, "");
    let sent = silent.sent();
    assert!(module(name, silent).is_err());
    assert_eq!(count(&sent, LIST), 1, "after a timeout");
}

/// Whatever comes on the way, one command asks the airbag for its list twice at most, also when it has to
/// connect again, and also when the person names it twice.
#[test]
fn a_new_connection_does_not_start_the_count_again() {
    let (name, id) = AIRBAG;
    let answers = [
        "STOPPED".into(),
        none(id),
        b1003(id),
        format!("{id} 10 0B 59 02 FF 90 03 55"),
    ];
    for first in &answers {
        for second in &answers {
            let sent = Times::default();
            let mut open = || {
                let link = Late::new(car(&[])).log_into(&sent);
                let link = link
                    .answer(LIST, 1, &end(first))
                    .answer(LIST, 2, &end(second));
                Ok(Box::new(link) as Box<dyn Transport>)
            };
            let named = [name.to_owned(), "AirBag".to_owned()];
            read::full_read(&psa(), &named, &mut open, &mut |_| Ok(())).unwrap();
            assert!(
                count(&sent, LIST) <= 2,
                "{first} {second}: {}",
                count(&sent, LIST)
            );
            sent.lock().unwrap().clear();
            read::test_report(&psa(), read::About::default(), &named, &mut open).unwrap();
            assert!(
                count(&sent, LIST) <= 2,
                "{first} {second}: {}",
                count(&sent, LIST)
            );
        }
    }
}

#[test]
fn a_module_that_is_not_for_safety_gets_a_third_reading() {
    let (name, id) = BODY;
    let read = |answers: [String; 3]| {
        let mut link = Late::new(car(&[]));
        for (nth, answer) in answers.iter().enumerate() {
            link = link.answer(LIST, nth + 1, &end(answer));
        }
        let sent = link.sent();
        (module(name, link), sent)
    };
    let damaged = format!("{id} 07 59 02 FF 90 03 5");
    let busy = format!("{id} 03 7F 19 21 00 00 00 00");
    for first in [&none(id), &damaged, &busy] {
        let (found, sent) = read([first.clone(), b1003(id), b1003(id)]);
        let found = found.unwrap();
        assert_eq!(
            (&found["ok"], codes(&found["codes"])),
            (&json!(true), vec!["B1003-55"])
        );
        assert_eq!(count(&sent, LIST), 3);
    }
    let (found, _) = read([b1003(id), none(id), none(id)]);
    let found = found.unwrap();
    assert!(found["ok"] == false && found["codes"].is_null(), "{found}");
    assert_eq!(codes(&found["seen_once"]), ["B1003-55"], "{found}");
    // What began as a longer list was not the one that came twice after it.
    let longer = format!("{id} 10 0B 59 02 FF 90 03 55");
    for (then, codes) in [(none(id), Value::Null), (b1003(id), json!("B1003-55"))] {
        let (found, _) = read([longer.clone(), then.clone(), then]);
        let found = found.unwrap();
        assert_eq!(found["ok"], false, "{found}");
        assert_eq!(found["codes"][0]["code"], codes, "{found}");
    }
}

/// A status may rightly change, and a damaged one looks like that. Only what came twice is given.
#[test]
fn a_status_that_came_once_is_not_given_for_the_one_that_came_twice() {
    let with = |status: &str| format!("652 07 59 02 FF 90 03 55 {status}");
    for second in ["28", "09"] {
        let link = Late::new(car(&[(LIST, &with("08"))])).answer(LIST, 2, &end(&with(second)));
        let sent = link.sent();
        let found = module("bsi", link).unwrap();
        assert_eq!(count(&sent, LIST), 3, "{second}");
        assert_eq!(found["ok"], true, "{second}: {found}");
        assert_eq!(found["codes"][0]["status"], "08", "{found}");
    }
    // A safety module gets no third reading, so both are shown and the list is not known.
    let airbag = |status: &str| end(&format!("644 07 59 02 FF 90 03 55 {status}"));
    let link = Late::new(car(&[]))
        .answer(LIST, 1, &airbag("08"))
        .answer(LIST, 2, &airbag("28"));
    let found = module("airbag", link).unwrap();
    assert_eq!(found["ok"], false);
    assert_eq!(
        codes(&found["seen_once"]),
        ["B1003-55", "B1003-55"],
        "{found}"
    );
}

/// The unit left its session, gave an empty list in the other one, and the codes come with the answer to
/// the request that ends it.
#[test]
fn a_list_that_comes_after_the_session_was_closed_is_not_lost() {
    let mut unit = car(&[
        (LIST, &none("652")),
        (
            "1001",
            "652 02 50 01 00 00 00 00 00\r\r>652 07 59 02 FF 90 03 55 08",
        ),
    ]);
    unit.answer_first(LIST, "652 03 7F 19 7F 00 00 00 00");
    let config = common::with_session(psa(), "bsi");
    let found = value(&read::module_faults(&config, unit, "bsi").unwrap());
    assert!(found["ok"] == false && found["codes"].is_null(), "{found}");
    assert_eq!(codes(&found["seen_once"]), ["B1003-55"], "{found}");
}

#[test]
fn units_of_other_cars_follow_the_same_rule() {
    for (profile, module, id, safety) in [
        ("audi-mqb", "engine", "7E8", false),
        ("audi-mqb", "steering", "77C", true),
    ] {
        let link = Late::new(car(&[(LIST, &none(id))])).answer(LIST, 2, &end(&b1003(id)));
        let sent = link.sent();
        let found = read::module_faults(&config(profile, None), Box::new(link), module).unwrap();
        assert!(!found.ok);
        assert_eq!(count(&sent, LIST), if safety { 2 } else { 3 }, "{module}");
    }
}

// ---- a full reading and what is said about it --------------------------------------------------------

fn full(mut open: impl FnMut() -> Box<dyn Transport>, modules: &[&str]) -> (Value, String) {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    let mut open = || Ok(open());
    let full = read::full_read(&psa(), &modules, &mut open, &mut |_| Ok(())).unwrap();
    let shown = value(&full.summary(std::path::Path::new("x"))).to_string();
    (value(&full), shown)
}

/// The first round found a code and then lost the connection. Every later round finds none.
#[test]
fn a_better_round_does_not_replace_a_code_that_was_seen() {
    let mut first = Some(());
    let open = || {
        let mut link = common::car(&[("03", NONE), ("07", NONE_PENDING), ("0A", NONE_PERMANENT)]);
        if first.take().is_some() {
            link.answer_first("03", P0171);
            link.answer_first("07", "STOPPED");
        }
        link as Box<dyn Transport>
    };
    let (full, shown) = full(open, &[]);
    assert_seen_once(&full["faults"]["data"]["stored"], "P0171");
    assert_eq!(full["faults"]["state"], "incomplete");
    assert!(
        shown.contains("only one") && !shown.contains("P0171"),
        "{shown}"
    );
}

#[test]
fn rounds_over_two_connections_count_together() {
    let mut first = Some(());
    let open = || {
        let mut link = common::car(&[]);
        if first.take().is_some() {
            link.answer_first("0A", "STOPPED");
        }
        link as Box<dyn Transport>
    };
    let (full, _) = full(open, &[]);
    assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
    assert_eq!(full["faults"]["data"]["stored"]["codes"], json!(["P0171"]));
}

#[test]
fn a_report_counts_what_was_seen_once_and_names_no_code() {
    let mut open = || {
        let link = clean()
            .answer("03", 1, &end(P0171))
            .answer(LIST, 2, &end(&b1003("644")));
        Ok(Box::new(link) as Box<dyn Transport>)
    };
    let modules = ["airbag".to_owned()];
    let report = read::test_report(&psa(), read::About::default(), &modules, &mut open).unwrap();
    for what in ["stored fault codes", "module airbag fault codes"] {
        let check = report
            .checks
            .iter()
            .find(|check| check.what == what)
            .unwrap();
        assert!(
            !check.answered && check.detail.contains("1 code"),
            "{}",
            check.detail
        );
        assert!(
            check
                .detail
                .contains("1 code was seen, though not in two readings"),
            "{}",
            check.detail
        );
    }
    let text = value(&report).to_string();
    assert!(!text.contains("P0171") && !text.contains("B1003"), "{text}");
}

/// A link that stops working after so many requests.
struct Dying(Box<Simulator>, usize);

impl Transport for Dying {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        if !line.text().starts_with("AT") {
            self.1 = self
                .1
                .checked_sub(1)
                .ok_or_else(|| io::Error::other("gone"))?;
        }
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        self.0.source()
    }
}

#[test]
fn a_link_that_dies_between_the_readings_leaves_a_result() {
    for requests in 2..9 {
        let faults = read::faults(&psa(), Box::new(Dying(car(&[]), requests))).unwrap();
        // 0100 twice, then 03 07 0A twice.
        assert_eq!(faults.stored.ok, requests >= 6, "{requests}");
        assert_eq!(faults.permanent.ok, requests >= 8, "{requests}");
        if requests >= 3 {
            assert!(value(&faults).to_string().contains("P0171"), "{requests}");
        }
    }
}
