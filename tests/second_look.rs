//! Ways in which a reply that lost something, or came at the wrong time, could look like good news: an
//! empty list of fault codes, or the value of another control unit.

mod common;

use argamak::common::Source;
use argamak::link::{Line, Transport};
use argamak::read;
use common::late::{Late, Times, count, when};
use common::{car, config, psa};
use serde_json::{Value, json};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LIST: &str = "190209";
const NONE: &str = "7E8 02 43 00 00 00 00 00 00";
const NONE_PENDING: &str = "7E8 02 47 00 00 00 00 00 00";
const NONE_PERMANENT: &str = "7E8 02 4A 00 00 00 00 00 00";
const P0171: &str = "7E8 04 43 01 01 71 00 00 00";

/// A safety module and one that is not, with the identifiers they answer on.
const AIRBAG: (&str, &str) = ("airbag", "644");
const BODY: (&str, &str) = ("bsi", "652");

fn end(text: &str) -> String {
    format!("{text}\r\r>")
}

fn none(id: &str) -> String {
    format!("{id} 03 59 02 FF 00 00 00 00")
}

/// A car without a code in its standard lists.
fn clean(misbehave: &[(&str, &str)]) -> Late {
    let mut all = vec![
        ("03", NONE),
        ("07", NONE_PENDING),
        ("0A", NONE_PERMANENT),
        (LIST, "NO DATA"),
    ];
    all.extend(misbehave);
    Late::new(car(&all))
}

fn dtc(link: Late) -> (Value, Times) {
    let sent = link.sent();
    let faults = read::faults(&psa(), Box::new(link)).unwrap();
    (serde_json::to_value(&faults).unwrap(), sent)
}

/// The list of one module, or `null` with the reason when nothing of it was read.
fn module(name: &str, link: Late) -> (Value, Times) {
    let sent = link.sent();
    let found = match read::module_faults(&psa(), Box::new(link), name) {
        Ok(found) => serde_json::to_value(&found).unwrap(),
        Err(reason) => json!({"ok": false, "codes": null, "seen_once": [], "reason": reason}),
    };
    (found, sent)
}

/// Gives `first` to the first request for the list of a module and an empty list to every later one, and
/// `late` behind the last.
fn list_of(unit: (&str, &str), first: &str, late: &str) -> (Value, Times) {
    let (name, id) = unit;
    let nth = if name == "airbag" { 2 } else { 3 };
    let link = clean(&[(LIST, &none(id))]).answer(LIST, 1, &end(first));
    let link = match late {
        "" => link,
        late => link.behind(LIST, nth, 10, late).behind(LIST, 2, 10, late),
    };
    module(name, link)
}

fn assert_not_known(list: &Value, what: &str) {
    assert_eq!(list["ok"], false, "{what}: {list}");
    assert_ne!(list["codes"], json!([]), "{what}: {list}");
}

// ---- what a frame can still prove ------------------------------------------------------------------------

/// The middle of "please wait" and of a list that has a code was lost, so that an empty list is left, and
/// the code stands where a frame is filled.
#[test]
fn uneven_filler_is_never_no_codes() {
    for (name, id) in [AIRBAG, BODY] {
        for joined in ["03 59 02 FF 90 03 55 08", "03  59 02 7F 9B C8 17 2F"] {
            let joined = format!("{id} {joined}");
            let (found, _) = list_of((name, id), &joined, "");
            assert_not_known(&found, &joined);
            // Every time the same: two equal readings prove nothing then.
            let (found, _) = module(name, clean(&[(LIST, &joined)]));
            assert_not_known(&found, &joined);
        }
    }
}

/// Four bytes of a code behind an empty list, or one byte too many, and nobody fills with that.
#[test]
fn what_no_unit_fills_with_is_no_filler() {
    for list in [
        "652 03 59 02 FF 08 08 08 08",
        "652 10 0B 59 02 FF 01 71 00\r652 21 08 90 03 55 08 08 08",
    ] {
        let (found, _) = module("bsi", clean(&[(LIST, list)]));
        assert_not_known(&found, list);
    }
    let one = "7E8 06 43 02 01 71 04 20 08";
    assert_not_known(&dtc(clean(&[("03", one)])).0["stored"], one);
    for filler in ["00", "55", "AA", "CC", "FF"] {
        let list = format!("652 03 59 02 FF {}", [filler; 4].join(" "));
        let (found, _) = module("bsi", clean(&[(LIST, &list)]));
        assert_eq!(found["ok"], true, "{list}: {found}");
    }
}

/// A last frame that lost bytes and is as long as it would be without any filler. What it ends in is what
/// it was filled with, and no list ends like that.
#[test]
fn a_list_that_ends_in_filler_is_damaged_also_when_it_is_so_twice() {
    for last in [
        "21 00 13 08 00 00",
        "21 08 13 08 00 00",
        "21 01 00 09 AA AA",
    ] {
        let list = format!("652 10 0B 59 02 FF 05 DB 08\r652 {last}");
        let (found, _) = module("bsi", clean(&[(LIST, &list)]));
        assert_not_known(&found, last);
    }
    let two = "7E8 10 08 43 03 C1 20 20 01\r7E8 21 55 55";
    let (faults, _) = dtc(clean(&[("03", two)]));
    assert_not_known(&faults["stored"], two);
    // The unit fills its frames, as its first answer showed, and one digit of the filler is in the code.
    let first = ("0100", "7E8 06 41 00 9E 3E 80 01 55");
    for cut in ["7E8 04 43 01 11 05", "7E8 04 43 01 11 25"] {
        let (faults, _) = dtc(clean(&[first, ("03", cut)]));
        assert_not_known(&faults["stored"], cut);
    }
    // As real units end theirs.
    let whole = "652 10 0B 59 02 FF 05 DB 08\r652 21 08 04 00 13 28";
    let (found, _) = module("bsi", clean(&[(LIST, whole)]));
    assert_eq!(found["ok"], true, "{found}");
}

/// Two units that offer the engine speed, and one that does not.
const BOTH: (&str, &str) = (
    "0100",
    "7E8 06 41 00 00 10 00 01 00\r7E9 06 41 00 00 10 00 01 00",
);
const ONE_OF_TWO: (&str, &str) = (
    "0100",
    "7E8 06 41 00 00 10 00 01 00\r7E9 06 41 00 80 00 00 01 00",
);

fn rpm(link: Late) -> (Value, Times) {
    let sent = link.sent();
    let live = read::live(&psa(), Box::new(link), &["rpm".to_owned()], 1).unwrap();
    (serde_json::to_value(&live.readings[0]).unwrap(), sent)
}

/// The name of one unit and the value of the next, with the end of the first line lost between them.
#[test]
fn a_value_is_never_given_under_the_name_of_another_unit() {
    let own = "7E8 04 41 0C 1A F8 00 00 00";
    let joined = "7E8 04 41 0C 00 00 00 00 00";
    let whole = format!("{own}\r7E9 04 41 0C 00 00 00 00 00");
    for (first, then) in [
        (joined, joined),
        (own, joined),
        ("7E8 04 41 0C 1A F8", "7E8 04 41 0C 00 00"),
    ] {
        let link = Late::new(car(&[BOTH, ("010C", then)]));
        let (value, sent) = rpm(link.answer("010C", 1, &end(first)));
        assert!(value["mean"].is_null(), "{first} {then}: {value}");
        let reason = value["reason"].as_str().unwrap();
        assert!(reason.contains("7E9"), "{reason}");
        assert!(count(&sent, "010C") <= 4);
    }
    // Lost once only, and the other unit is there the next time.
    let link = Late::new(car(&[BOTH, ("010C", &whole)]));
    let (value, _) = rpm(link.answer("010C", 1, &end(joined)));
    assert_eq!(value["mean"], 1726.0, "{value}");
    // Most gearboxes answer the first question and offer no engine speed. Nobody waits for them.
    let (value, sent) = rpm(Late::new(car(&[ONE_OF_TWO, ("010C", own)])));
    assert_eq!(value["mean"], 1726.0, "{value}");
    assert_eq!(count(&sent, "010C"), 1);
}

#[test]
fn a_list_is_never_given_under_the_name_of_another_unit() {
    // 7E8 has P0171 and P0420, 7E9 has P0300 and was not heard before.
    let whole = "7E8 06 43 02 01 71 04 20 00\r7E9 04 43 01 03 00 00 00 00";
    let joined = "7E8 04 43 01 03 00 00 00 00";
    for nth in 1..=2 {
        let (faults, _) = dtc(clean(&[("03", whole)]).answer("03", nth, &end(joined)));
        let codes = faults["stored"]["codes"].to_string();
        for code in ["P0171", "P0420", "P0300"] {
            assert!(codes.contains(code), "{nth} {code}: {faults}");
        }
    }
    // The same loss every time: the other unit is known, and is missing.
    let (faults, _) = dtc(clean(&[BOTH, ("03", joined)]));
    assert_not_known(&faults["stored"], joined);
}

/// The line of the second unit was lost with the end of the one before, in every reply of the car.
#[test]
fn a_reply_without_its_line_end_is_not_the_whole_reply() {
    let first = ("0100", "7E8 06 41 00 9E 3E 80 01 00");
    let mut link = clean(&[first]);
    for nth in 1..=3 {
        for (command, none) in [("03", NONE), ("07", NONE_PENDING), ("0A", NONE_PERMANENT)] {
            link = link.answer(command, nth, &format!("{none}>"));
        }
    }
    let (faults, _) = dtc(link);
    for list in ["stored", "pending", "permanent"] {
        assert_not_known(&faults[list], list);
    }
}

#[test]
fn a_short_first_answer_does_not_make_a_shorter_value_good() {
    let cut = ("0100", "7E8 06 41 00 9E 3E 80 01");
    let link = Late::new(car(&[cut, ("010C", "7E8 04 41 0C 18 C0 00 00 00")]));
    let (value, _) = rpm(link.answer("010C", 1, &end("7E8 04 41 0C C0 00")));
    assert_eq!(value["mean"], 1584.0, "{value}");
}

/// Two short values of which each may be a filled one that lost bytes.
#[test]
fn two_short_values_that_differ_are_no_proof_of_each_other() {
    let cut = ("0100", "7E8 06 41 00 9E 3E 80 01");
    let link = Late::new(car(&[cut, ("010C", "7E8 04 41 0C 1A F8")]));
    let link = link.answer("010C", 1, &end("7E8 04 41 0C F8 00"));
    let (value, _) = rpm(link.answer("010C", 2, &end("7E8 04 41 0C 1A 00")));
    assert_eq!(value["mean"], 1726.0, "{value}");
    // One that ends in no filler has lost nothing, and is not asked for twice.
    let link = Late::new(car(&[cut, ("010C", "7E8 04 41 0C 1A F8")]));
    let (value, sent) = rpm(link);
    assert_eq!((&value["mean"], count(&sent, "010C")), (&json!(1726.0), 1));
}

/// One unit asked for time, and the line in which the other one did ran together with an answer.
#[test]
fn the_end_of_please_wait_is_not_taken_for_a_value() {
    let wait = |id: &str, fill: &str| format!("{id} 03 7F 01 78{fill}");
    for (fill, joined) in [
        ("", "7E8 04 41 0C 01 78"),
        (" 00 00 00 00", "7E8 04 41 0C 1A 00 00 00 00"),
    ] {
        let room = if fill.is_empty() { "" } else { " 00 00 00" };
        let first = wait("7E8", fill);
        let (own, other) = (
            format!("7E8 04 41 0C 1A F8{room}"),
            format!("7E9 04 41 0C 1B 04{room}"),
        );
        let whole = format!("{first}\r{own}\r{}\r{other}", wait("7E9", fill));
        let link = Late::new(car(&[BOTH, ("010C", &whole)]));
        let link = link.answer("010C", 1, &end(&format!("{first}\r{joined}\r{other}")));
        assert_eq!(rpm(link).0["mean"], 1726.0, "{joined}");
    }
}

/// One real unit cuts some short frames and fills others. An empty list says the same either way.
#[test]
fn an_empty_list_in_a_cut_frame_is_read_from_a_unit_that_fills_others() {
    let (faults, _) = dtc(clean(&[
        ("0100", "7E8 06 41 00 9E 3E 80 01 00"),
        ("03", "7E8 02 43 00"),
    ]));
    assert_eq!(faults["stored"]["ok"], true, "{faults}");
    assert_eq!(faults["stored"]["codes"], json!([]), "{faults}");
}

/// One byte came twice and made a short last frame full.
#[test]
fn a_doubled_byte_is_not_taken_for_filler() {
    let whole = "652 10 0C 62 F0 80 96 64 99\r652 21 23 80 41 42 43 44";
    let damaged = "652 10 0C 62 F0 80 96 64 99\r652 21 23 80 41 41 42 43 44";
    let link = Late::new(car(&[("22F080", whole)])).answer("22F080", 1, &end(damaged));
    let sent = link.sent();
    let found = read::identify(&psa(), Box::new(link), "bsi", true).unwrap();
    let one = found.identifiers.iter().find(|one| one.id == "F080");
    assert_eq!(
        one.unwrap().raw.as_deref(),
        Some("96 64 99 23 80 41 42 43 44")
    );
    assert_eq!(count(&sent, "22F080"), 2);
}

// ---- what an adapter says ----------------------------------------------------------------------------------

#[test]
fn only_a_yes_is_a_yes() {
    for (command, name) in [
        ("ATSH 744", "airbag"),
        ("ATCRA 644", "airbag"),
        ("ATSH 752", "bsi"),
    ] {
        for no in ["NOT OK", "NOT OK\rOK?NO", "NO OK"] {
            let link = Late::new(car(&[(command, no)]));
            let (_, sent) = module(name, link);
            assert_eq!(count(&sent, LIST), 0, "{command} {no}");
        }
    }
}

/// "?" is a clear answer to the setting it follows, unless the adapter says more, or nothing was sent.
#[test]
fn a_restart_beside_a_refused_setting_is_not_overlooked() {
    for (command, answer) in [
        ("ATSTFF", "?\rELM327 v1.5\r\r>"),
        ("ATAT0", "?\rELM327 v1.5\r\r>"),
        ("ATAT0", "?\r\r>ELM327 v1.5\r\r>"),
        ("ATAT0", "OK\r\r>?\r\r>"),
    ] {
        let (_, sent) = module("airbag", clean(&[]).answer(command, 1, answer));
        assert_eq!(count(&sent, LIST), 0, "{command} {answer:?}");
        let link = clean(&[]).answer(command, 1, answer);
        let sent = link.sent();
        let _ = read::faults(&psa(), Box::new(link));
        assert_eq!(count(&sent, "03"), 0, "{command} {answer:?}");
    }
}

#[test]
fn a_voltage_that_no_car_has_is_not_known() {
    for (said, volts) in [
        ("12.4V", Some(12.4)),
        ("6.0V", Some(6.0)),
        ("2.4V", None),
        ("124V", None),
        ("24.8V", None),
        ("12V", None),
        ("0.0V", None),
        ("1.24V", None),
        (".4V", None),
        ("12.V", None),
    ] {
        let status = read::status(&psa(), car(&[("ATRV", said)])).unwrap();
        assert_eq!(status.voltage, volts, "{said}");
        let status = serde_json::to_value(&status).unwrap();
        let reason = status["voltage_reason"].as_str();
        assert_eq!(reason.is_some(), volts.is_none(), "{said}: {status}");
    }
}

/// The first reset gives a prompt and nothing else.
#[test]
fn a_reset_that_is_answered_by_a_bare_prompt_is_sent_again() {
    let link = Late::new(car(&[])).answer("ATZ", 1, "\r>");
    let sent = link.sent();
    let status = read::status(&psa(), Box::new(link)).unwrap();
    assert!(status.car_answers);
    assert_eq!(count(&sent, "ATZ"), 2);
}

// ---- when a unit is asked again ------------------------------------------------------------------------------

#[test]
fn a_safety_module_is_asked_again_only_after_a_reply_of_its_own() {
    for first in [
        // It said no, and the adapter that nobody else answered.
        "644 03 7F 19 11 00 00 00 00\rNO DATA",
        "644 03 7F 19 21 00 00 00 00\rNO DATA",
        "644 03 7F 19 11\rNO DATA",
        // Another unit, whose line is damaged.
        "645 03 7F 19 21 00 00 00 0",
        // It asked for time, and a space or a byte was lost.
        "644 03 7F 1978 00 00 00 00",
        "644 037F 19 78 00 00 00 00",
        "644 03 7F 78 00 00 00 00",
        "644 03 7F 78",
        // A refusal that lost some of its filler, or came with a line that is damaged.
        "644 03 7F 19 21 00 00 00",
        "644 03 7F 19 11 00",
        "644 03 7F 19 11 00 00 00 00\r644 07 59 02 FF",
        "644 03 7F 19 11 00 00 00 00\r644 21",
        // What is left does not say whether it was one.
        "644 03 7F",
        "644 03",
        "644",
        "44 07 59 02 FF 90 03 55 08",
        "644 07 59 02 FF 90\r644 03",
    ] {
        let (found, sent) = list_of(AIRBAG, first, "");
        assert_not_known(&found, first);
        assert_eq!(count(&sent, LIST), 1, "{first}: {found}");
    }
    // A refusal of any other module is one too, and is given as that.
    let (found, _) = module(
        "bsi",
        clean(&[(LIST, "652 03 7F 19 11 00 00 00 00\rNO DATA")]),
    );
    let reason = found["reason"].as_str().unwrap();
    assert!(reason.contains("not supported"), "{reason}");
}

/// The simulated car on a link that remembers when each request went out.
struct Clock(
    Box<argamak::link::sim::Simulator>,
    Arc<Mutex<Vec<(Instant, String)>>>,
);

impl Transport for Clock {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        let sent = (Instant::now(), line.text().to_owned());
        self.1.lock().unwrap().push(sent);
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        self.0.source()
    }
}

/// Whatever is wrong with "busy", and whatever came before it.
#[test]
fn a_busy_unit_gets_a_pause_before_every_repeat() {
    let pauses = |command: &str, answers: [&str; 2], read: &dyn Fn(Box<dyn Transport>)| {
        let mut link = car(&[(command, answers[1])]);
        link.answer_first(command, answers[0]);
        let log = Arc::default();
        read(Box::new(Clock(link, Arc::clone(&log))));
        let log = log.lock().unwrap();
        let sent = log.iter().filter(|(_, line)| line == command);
        let sent: Vec<Instant> = sent.map(|(at, _)| *at).collect();
        sent.windows(2)
            .map(|two| two[1] - two[0])
            .collect::<Vec<_>>()
    };
    let zone = |link: Box<dyn Transport>| {
        drop(common::read_zones(&psa(), link, "bsi", Some("A001")));
    };
    let least = Duration::from_millis(200);
    // Each of them lost a byte.
    for cut in ["652 03 7F 22 21 00 00", "652 03 7F 22 21 0"] {
        let waited = pauses("22A001", [cut, "652 04 62 A0 01 01 00 00 00"], &zone);
        assert!(
            !waited.is_empty() && waited[0] >= least,
            "{cut}: {waited:?}"
        );
    }
    let status = |link: Box<dyn Transport>| drop(read::status(&psa(), link));
    let first = "7E8 06 41 00 00 10 00 00 00";
    let waited = pauses("0100", [first, "7E8 03 7F 01 21 00 00 00 00"], &status);
    assert!(waited.len() > 1 && waited[1] >= least, "{waited:?}");
}

/// The list was given, then the module was silent, and then it refused: that is the third time.
#[test]
fn a_refusal_after_silence_is_no_reason_for_a_fourth_request() {
    let link = clean(&[(LIST, &none("652"))])
        .answer(LIST, 2, &end("NO DATA"))
        .answer(LIST, 3, &end("652 03 7F 19 11 00 00 00 00"));
    let (found, sent) = module("bsi", link);
    assert_not_known(&found, "refused");
    assert_eq!(count(&sent, LIST), 3, "{found}");
}

#[test]
fn a_unit_that_asks_for_time_does_not_hide_the_one_that_answered() {
    let first = "7E8 06 41 00 9E 3E 80 01 00\r7E9 03 7F 01 78 00 00 00 00";
    let status = read::status(&psa(), car(&[("0100", first)])).unwrap();
    assert_eq!(
        status.control_units,
        ["7E8", "7E9"],
        "{:?}",
        status.car_reason
    );
}

// ---- what a unit said besides ----------------------------------------------------------------------------------

/// Text that shows a list with a code, though nobody can read it whole.
fn more_than_nothing(id: &str) -> Vec<String> {
    [
        // the beginning of a longer one
        "07",
        "07 59",
        "07 59 02 FF",
        "10 0B 59 02 FF",
        // one bad character
        "07 59 02 FF 90 03 55 08?",
        "07 59 02 FF 90 03 5X 08",
        "0? 59 02 FF 90 03 55 08",
        // a code that the module cannot report in that state
        "07 59 02 09 90 03 55 50",
    ]
    .map(|bytes| format!("{id} {bytes}"))
    .into()
}

#[test]
fn a_beginning_of_a_longer_list_is_not_forgotten() {
    for unit in [AIRBAG, BODY] {
        let empty = none(unit.1);
        for seen in more_than_nothing(unit.1) {
            // Behind the last answer, whole lines or not.
            for late in [seen.clone(), end(&seen)] {
                let (found, _) = list_of(unit, &empty, &late);
                assert_not_known(&found, &late);
            }
            // As the answer itself, with empty lists after it.
            if !seen.contains(['?', 'X']) {
                let (found, _) = list_of(unit, &seen, "");
                assert_not_known(&found, &seen);
            }
        }
        // A lost line end joined it to the empty list.
        let joined = format!("{empty}{} 07 59 02 FF 90 03 55 08", unit.1);
        let (found, _) = list_of(unit, &joined, "");
        assert_not_known(&found, &joined);
    }
    // What may as well be the empty list proves nothing against two good readings.
    for damaged in [
        "652 03 59 02 F",
        "652 03 59 02 FF 00 00 0",
        "652 03",
        "652 0",
    ] {
        let (found, _) = list_of(BODY, damaged, "");
        assert_eq!(found["ok"], true, "{damaged}: {found}");
        assert_eq!(found["codes"], json!([]), "{damaged}: {found}");
    }
}

#[test]
fn a_beginning_of_a_longer_standard_list_is_not_forgotten() {
    for seen in [
        "7E8 04",
        "7E8 04 43",
        "7E8 10 08 43",
        "7E8 04 43 01 01 71 00 00 0X",
        "7E8 04 43 01 01 71 00 00 00?",
    ] {
        for nth in 1..=2 {
            let (faults, _) = dtc(clean(&[]).behind("0A", nth, 10, seen));
            assert_not_known(&faults["stored"], seen);
        }
        // Among the answers to another list, joined to it by a lost line end.
        let joined = format!("{NONE_PENDING}{}", P0171);
        let (faults, _) = dtc(clean(&[]).answer("07", 2, &end(&joined)));
        assert_not_known(&faults["stored"], &joined);
    }
    // Two codes are announced and one is there, or one of the two is empty.
    for list in ["7E8 04 43 02 01 71 00 00 00", "7E8 06 43 02 01 71 00 00 00"] {
        let (faults, _) = dtc(clean(&[]).answer("03", 1, &end(list)));
        assert_not_known(&faults["stored"], list);
        assert_eq!(faults["pending"]["ok"], true, "{faults}");
    }
    // More codes were announced than two later readings have.
    let one = clean(&[("03", P0171)]).answer("03", 1, &end("7E8 10 08 43 03 01 71"));
    let (faults, _) = dtc(one);
    assert_eq!(faults["stored"]["ok"], false, "{faults}");
    assert_eq!(faults["stored"]["codes"], json!(["P0171"]), "{faults}");
    // A damaged list that may be the one that came whole twice.
    let one = clean(&[("03", P0171)]).answer("03", 1, &end("7E8 04 43 01 71 00 00 00"));
    assert_eq!(dtc(one).0["stored"]["ok"], true);
}

/// The codes that came once, of a list of the whole car or of one module.
fn seen_once(list: &Value) -> Vec<&str> {
    let codes = list["seen_once"].as_array().into_iter().flatten();
    let codes = codes.map(|one| one.as_str().or_else(|| one["code"].as_str()).unwrap());
    codes.collect()
}

/// The first answer, or something that comes behind the last one.
fn standard_lists(then: &str, seen: &str) -> [Value; 2] {
    let first = clean(&[("03", then)]).answer("03", 1, &end(seen));
    let late = clean(&[("03", then)]).behind("0A", 2, 10, &end(seen));
    [first, late].map(|link| dtc(link).0["stored"].take())
}

/// The digits are all there, and only a space, the length or the name of the unit is not.
#[test]
fn a_code_is_read_by_its_digits() {
    for seen in [
        "652 0759 02 FF 90 03 55 08",
        "65207 59 02 FF 90 03 55 08",
        "652 07 5902FF90 03 5508",
        "652075902FF90035508",
        "652 00 59 02 FF 90 03 55 08",
        "652 59 02 FF 90 03 55 08",
        "52 07 59 02 FF 90 03 55 08",
        "2 07 59 02 FF 90 03 55 08",
        "07 59 02 FF 90 03 55 08",
        "59 02 FF 90 03 55 08",
        "5902 FF 90 03 55 08",
    ] {
        for (first, late) in [(seen, ""), (&none("652")[..], seen)] {
            let (found, _) = list_of(BODY, first, late);
            assert_not_known(&found, seen);
            // An adapter that shows no names has lost its settings, and nothing more is read with it.
            if !first.starts_with("59") {
                assert_eq!(seen_once(&found), ["B1003-55"], "{seen}: {found}");
            }
        }
    }
    for seen in [
        "7E8 0443 01 01 71 00 00 00",
        "7E804 43 01 01 71 00 00 00",
        "E8 04 43 01 01 71 00 00 00",
        "43 01 01 71",
        "4301 01 71",
        "0: 43 01 01 71",
    ] {
        for found in standard_lists(NONE, seen) {
            assert_not_known(&found, seen);
            assert_eq!(seen_once(&found), ["P0171"], "{seen}: {found}");
        }
    }
    // Only that there was more than nothing can be read.
    for seen in ["7E8 0443", "43 01"] {
        for found in standard_lists(NONE, seen) {
            assert_not_known(&found, seen);
        }
    }
}

/// As many codes as the list that came twice, and others.
#[test]
fn a_code_in_a_damaged_list_is_not_lost_behind_another_list() {
    let two = "7E8 06 43 02 01 71 03 00 00";
    for (then, seen, code) in [
        // Only the filler is damaged.
        (P0171, "7E8 04 43 01 04 20 00 00 0X", "P0420"),
        (
            "7E8 04 43 01 04 20 00 00 00",
            "7E8 04 43 01 01 71 00 00",
            "P0171",
        ),
        (
            "7E8 04 43 01 04 20 00 00 00",
            "7E8 04 43 01 01 71 00",
            "P0171",
        ),
        // The first of two can be read, or the second is none.
        (two, "7E8 06 43 02 04 20", "P0420"),
        (two, "7E8 06 43 02 04 20 0", "P0420"),
        (two, "7E8 06 43 02 04 20 00 00 00", "P0420"),
        (two, "7E8 10 08 43 03 04 20", "P0420"),
    ] {
        for found in standard_lists(then, seen) {
            assert_eq!(found["ok"], false, "{seen}: {found}");
            assert_eq!(seen_once(&found), [code], "{seen}: {found}");
        }
    }
    let two = "652 10 0B 59 02 FF 90 03 55\r652 21 50 90 04 11 50 00 00";
    for seen in [
        "652 10 0B 59 02 FF 01 71 00\r652 21 08 00 00 00 08 00 00",
        "652 10 0F 59 02 FF 01 71 00\r652 21 08 90 05",
    ] {
        let link = clean(&[(LIST, two)]).answer(LIST, 1, &end(seen));
        let (found, _) = module("bsi", link);
        assert_eq!(found["ok"], false, "{seen}: {found}");
        assert_eq!(seen_once(&found), ["P0171-00"], "{seen}: {found}");
    }
}

/// Every way in which a list with a code, alone or behind "please wait", loses one run of characters. Two empty
/// ones after it are believed only when next to nothing is left of it.
#[test]
fn what_cannot_be_the_empty_list_is_told() {
    let list = "652 07 59 02 FF 90 03 55 08";
    let wait = "652 03 7F 19 78 00 00 00 00\r";
    let alone = (0..list.len()).flat_map(|at| (at + 1..=list.len()).map(move |end| (at, end)));
    let alone = alone.map(|(at, end)| format!("{}{}", &list[..at], &list[end..]));
    let both = (0..wait.len()).flat_map(|at| (0..list.len()).map(move |end| (at, end)));
    let both = both.map(|(at, end)| format!("{}{}", &wait[..at], &list[end..]));
    for cut in alone.chain(both) {
        let (found, _) = list_of(BODY, &cut, "");
        // Without the name of the unit and the beginning of "please wait".
        let left = cut.replace(' ', "");
        let left = left.strip_prefix("652").unwrap_or(&left);
        let same = left.bytes().zip("037F1978".bytes());
        let same = same.take_while(|(one, other)| one == other).count();
        if found["ok"] == true {
            assert!(left.len() - same < 4, "{cut:?}: {found}");
        }
    }
    assert_eq!(list_of(BODY, &format!("{wait}{list}"), "").0["ok"], false);
}

/// The first piece is there when the next question is due, and the rest comes a moment later.
#[test]
fn a_late_answer_in_two_pieces_is_waited_for() {
    let link = clean(&[]).answer("03", 2, &format!("{}7E8 04 43", end(NONE)));
    let (faults, _) = dtc(link.behind("03", 2, 50, " 01 01 71 00 00 00\r\r>"));
    assert_not_known(&faults["stored"], "in two pieces");
    assert_eq!(faults["stored"]["seen_once"], json!(["P0171"]), "{faults}");
}

#[test]
fn a_code_behind_a_word_that_ends_the_connection_is_not_lost() {
    for word in ["STOPPED", "BUS ERROR", "CAN ERROR", "?"] {
        for nth in 1..=2 {
            // In one packet, and a moment later.
            let one = clean(&[]).answer("0A", nth, &format!("{}{}", end(word), end(P0171)));
            let two = clean(&[]).answer("0A", nth, &end(word));
            let two = two.behind("0A", nth, 100, &end(P0171));
            for link in [one, two] {
                let (faults, _) = dtc(link);
                assert_eq!(faults["stored"]["ok"], false, "{word} {nth}: {faults}");
                assert_eq!(
                    faults["stored"]["seen_once"],
                    json!(["P0171"]),
                    "{word} {nth}: {faults}"
                );
            }
        }
    }
}

/// The first answer comes once more and is taken for the second, and the true second one is behind it.
#[test]
fn the_first_answer_once_more_does_not_confirm_itself() {
    let code = "644 07 59 02 FF 90 03 55 08";
    let link = clean(&[(LIST, &none("644"))]).behind(LIST, 2, 900, &end(code));
    let (found, sent) = module("airbag", link);
    assert_not_known(&found, "behind");
    assert_eq!(found["seen_once"][0]["code"], "B1003-55", "{found}");
    assert_eq!(count(&sent, LIST), 2);
}

/// The two seconds begin when the first answer is there, which takes a second here. The link does not count
/// the moment in which the program itself is busy.
#[test]
fn the_pause_between_two_readings_begins_behind_the_first() {
    let least = Duration::from_millis(2900);
    let (_, sent) = dtc(clean(&[]));
    assert!(when(&sent, "03")[1] - when(&sent, "0A")[0] >= least);
    let (_, sent) = list_of(AIRBAG, &none("644"), "");
    assert!(when(&sent, LIST)[1] - when(&sent, LIST)[0] >= least);
}

/// The link breaks while nothing is due.
#[test]
fn a_link_that_breaks_in_the_pause_is_named() {
    struct Breaks(Late, bool);
    impl Transport for Breaks {
        fn send(&mut self, line: &Line) -> io::Result<()> {
            self.1 = line.text() == LIST;
            self.0.send(line)
        }
        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            match self.0.receive(timeout)? {
                None if self.1 => Err(io::Error::other("the radio is gone")),
                some => Ok(some),
            }
        }
        fn source(&self) -> Source {
            self.0.source()
        }
    }
    let link = Breaks(clean(&[(LIST, &none("644"))]), false);
    let found = read::module_faults(&psa(), Box::new(link), "airbag").unwrap();
    let found = serde_json::to_value(&found).unwrap();
    let reason = found["reason"].as_str().unwrap();
    assert!(reason.contains("the radio is gone"), "{reason}");
    assert_eq!(found["readings"], 1);
}

/// A line that lost its length, its name or its spaces, or that ran together with another one, may still say
/// "please wait" or "no". The unit may be at work then, so nobody asks it again.
#[test]
fn a_refusal_counts_whatever_stands_around_it() {
    for first in [
        "644 03 59 02 FF 00 00 00 00 03 7F 19 78 00 00 00 00",
        "644 03 59 02 FF 03 7F 19 78",
        "644 03 59 02 FF 03 7F 19 11",
        "644 03 59 02 FF 00 00 00 00 03 7 F 19 11",
        "644 00 7F 19 78 00 00 00 00",
        "644 03 7 F 19 78",
    ] {
        let (found, sent) = list_of(AIRBAG, first, "");
        assert_not_known(&found, first);
        assert_eq!(count(&sent, LIST), 1, "{first}: {found}");
    }
    for first in [
        "7E8 00 7F 01 78 00 00 00 00",
        "7E8 03 7 F 01 78",
        "7E8 04 41 0C 1A F8 00 00 00 03 7F 01 78 00 00 00 00",
        "7E8 04 41 0C 1A 03 7F 01 78",
        // A part of a long answer that has no beginning.
        "7E8 23 7F 01 78 00 00 00 00",
    ] {
        let link = Late::new(car(&[("010C", "7E8 04 41 0C 1A F8 00 00 00")]));
        let (value, sent) = rpm(link.answer("010C", 1, &end(first)));
        assert!(value["mean"].is_null(), "{first}: {value}");
        assert_eq!(count(&sent, "010C"), 1, "{first}: {value}");
    }
    // Four bytes without a name look like an identifier of 29 bits.
    for first in ["03 7F 22 78", "03 7F 22 78 00 00 00 00"] {
        let link = Late::new(car(&[])).answer("22F120", 1, &end(first));
        let sent = link.sent();
        let found = read::identify(&config("volvo-spa", None), Box::new(link), "cem", false);
        assert_eq!(count(&sent, "22F120"), 1, "{first}: {:?}", found.err());
    }
}

/// The same bytes are no refusal where a whole frame has them as its data, and a whole answer behind a whole
/// "please wait" is how slow units answer.
#[test]
fn a_refusal_is_not_seen_in_whole_answers() {
    let list = "644 03 7F 19 78 00 00 00 00\r644 03 59 02 FF 00 00 00 00";
    let (found, sent) = module("airbag", clean(&[(LIST, list)]));
    assert_eq!(
        (&found["ok"], count(&sent, LIST)),
        (&json!(true), 2),
        "{found}"
    );
    for list in [
        "652 07 59 02 FF 7F 01 78 08",
        "652 10 0B 59 02 FF 7F 01 78\r652 21 08 7F 19 78 08 00 00",
    ] {
        let (found, sent) = module("bsi", clean(&[(LIST, list)]));
        assert_eq!(
            (&found["ok"], count(&sent, LIST)),
            (&json!(true), 2),
            "{found}"
        );
    }
}

/// One space is lost, and every digit is there.
#[test]
fn a_long_list_that_lost_a_space_keeps_its_codes() {
    for seen in [
        "652 100B 59 02 FF 01 71 00\r652 21 08 90 03 55 08 00 00",
        "652 10 0B 59 02 FF 01 71 00\r652 2108 90 03 55 08 00 00",
        "65210 0B 59 02 FF 01 71 00\r652 21 08 90 03 55 08 00 00",
    ] {
        for (first, late) in [(seen, ""), (&none("652")[..], seen)] {
            let (found, _) = list_of(BODY, first, late);
            assert_not_known(&found, seen);
            assert_eq!(
                seen_once(&found),
                ["P0171-00", "B1003-55"],
                "{seen}: {found}"
            );
        }
    }
    let three =
        "652 10 0F 59 02 FF 01 71 00\r652 21 0890 03 55 08 C1 20\r652 22 00 08 00 00 00 00 00";
    let (found, _) = list_of(BODY, three, "");
    assert_eq!(
        seen_once(&found),
        ["P0171-00", "B1003-55", "U0120-00"],
        "{found}"
    );
}

/// A damaged answer counts for the list that it seems to be of and for the one that was being asked for:
/// nobody knows whether its first byte is still the service.
#[test]
fn a_damaged_list_counts_for_every_list_that_it_may_be_of() {
    let during_stored = clean(&[]).answer("03", 1, &end("7E8 04 47 01 01 71 00"));
    let during_pending = clean(&[]).answer("07", 1, &end("7E8 04 43 01 01 71 00 00"));
    for (link, own, other) in [
        (during_stored, "pending", "stored"),
        (during_pending, "stored", "pending"),
    ] {
        let (faults, _) = dtc(link);
        assert_eq!(seen_once(&faults[own]), ["P0171"], "{}", faults[own]);
        assert_not_known(&faults[own], own);
        assert_not_known(&faults[other], other);
    }
}

/// What is left of a list can begin with a byte of a code that looks like the service of another list.
#[test]
fn a_list_that_lost_its_service_counts_for_the_one_that_was_asked_for() {
    // The second one is as long as it says, with filler in the place of what was lost.
    for left in ["7E8 06 59 01 07 00", "7E8 04 59 01 00 00 00"] {
        let link = clean(&[]).answer("07", 1, &end(left));
        assert_not_known(&dtc(link).0["pending"], left);
    }
}

/// Two lists of what the engine unit offers, one with the engine speed and one without it. That every unit has
/// answered the second time says nothing about which of them is right.
#[test]
fn of_two_different_lists_the_second_alone_is_not_believed() {
    let with = "7E8 06 41 00 00 10 00 00 00";
    let without = "7E8 06 41 00 80 00 00 00 00\r7E9 06 41 00 80 00 00 00 00";
    let own = ("010C", "7E8 04 41 0C 1A F8 00 00 00");
    let link = Late::new(car(&[("0100", without), own]));
    let (value, sent) = rpm(link.answer("0100", 1, &end(with)));
    assert_eq!(value["state"], "unsupported", "{value}");
    assert_eq!(count(&sent, "0100"), 3);
    // Each time another one.
    let link = Late::new(car(&[("0100", without), own]));
    let link = link.answer("0100", 1, &end(with));
    let (value, sent) = rpm(link.answer("0100", 3, &end(with)));
    assert_eq!(value["state"], "error", "{value}");
    assert_eq!(count(&sent, "0100"), 4);
}
