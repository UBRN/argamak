//! How often one thing is asked, what a value is worth that came in a short frame, and an adapter that is
//! set up in its own way or refuses a setting.

mod common;

use argamak::car::{Config, Elm, ElmError, Request};
use argamak::knowledge::CanId;
use argamak::link::Transport;
use argamak::link::sim::Simulator;
use argamak::read;
use common::late::{Late, count};
use common::{Log, car, config, logged, psa, sent_after, times, with_session};
use serde_json::Value;
use std::io;
use std::time::Duration;

const ENGINE: CanId = CanId::standard(0x7E8);
const BODY: CanId = CanId::standard(0x652);

fn rpm() -> Vec<String> {
    vec!["rpm".to_owned()]
}

fn requests(log: &Log) -> Vec<String> {
    let log = log.lock().unwrap();
    log.iter()
        .filter(|line| !line.starts_with("AT"))
        .cloned()
        .collect()
}

// ---- a value in a short frame -----------------------------------------------------------------------

/// As real cars do: every short answer ends where its message ends.
const CUT: (&str, &str) = ("0100", "7E8 06 41 00 9E 3E 80 01");

/// Gives the next of these answers to every request for one value.
struct Next(Box<Simulator>, &'static str, Vec<&'static str>);

impl Transport for Next {
    fn send(&mut self, line: &argamak::link::Line) -> io::Result<()> {
        if line.text() == self.1 && !self.2.is_empty() {
            let answer = self.2.remove(0);
            self.0.answer(self.1, answer);
        }
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> argamak::common::Source {
        self.0.source()
    }
}

#[test]
fn a_live_value_that_changes_between_two_readings_is_given() {
    let turning = vec![
        "7E8 04 41 0C 1A F8",
        "7E8 04 41 0C 1A FC",
        "7E8 04 41 0C 1B 04",
        "7E8 04 41 0C 1B 08",
    ];
    let car = Next(car(&[CUT]), "010C", turning);
    let live = read::live(&psa(), Box::new(car), &rpm(), 2).unwrap();
    let rpm = &live.readings[0];
    assert_eq!(
        (rpm.state, rpm.count, rpm.failed),
        ("ok", 2, 0),
        "{:?}",
        rpm.reason
    );
    // The second one ends as filler does, and the third does not.
    assert_eq!((rpm.min, rpm.max), (Some(1726.0), Some(1729.0)));
}

/// Nobody can tell a voltage or a counter of a module from a part number by its bytes.
#[test]
fn a_changing_value_of_a_module_is_called_that_and_not_damaged() {
    let volts = vec![
        "652 05 62 A0 01 00 70",
        "652 05 62 A0 01 00 80",
        "652 05 62 A0 01 00 90",
        "652 05 62 A0 01 00 A0",
    ];
    let car = Next(car(&[]), "22A001", volts);
    let zones = common::read_zones(&psa(), Box::new(car), "bsi", Some("A001")).unwrap();
    let reason = zones.zones[0].reason.as_deref().unwrap();
    assert!(
        reason.contains("changes") && !reason.contains("cut off"),
        "{reason}"
    );
}

#[test]
fn a_short_value_is_asked_for_once_more_and_compared() {
    for (first, then, value, asked) in [
        // no filler ends like that
        ("652 04 62 A0 03 2D", "652 04 62 A0 03 2D", Some("2D"), 1),
        ("652 04 62 A0 03 20", "652 04 62 A0 03 20", Some("20"), 2),
        // a full frame proves itself
        (
            "652 06 62 A0 03 11 33 00",
            "652 06 62 A0 03 11 22 33 00",
            Some("11 22 33"),
            2,
        ),
        // two of three
        ("652 04 62 A0 03 20", "652 04 62 A0 03 00", Some("00"), 3),
        ("652 04 62 A0 03 20", "NO DATA", None, 2),
        ("652 04 62 A0 03 20", "652 04 62 A0 0", None, 2),
        ("652 04 62 A0 03 20", "652 03 7F 22 31", None, 2),
    ] {
        let (mut car, log) = logged(&[("22A003", then)]);
        car.answer_first("22A003", first);
        let zones = common::read_zones(&psa(), car, "bsi", Some("A003")).unwrap();
        assert_eq!(zones.zones[0].raw.as_deref(), value, "{first} {then}");
        assert_eq!(zones.zones[0].reason.is_none(), value.is_some());
        assert_eq!(times(&log, "22A003"), asked, "{first} {then}");
    }
}

// ---- one limit for every reason to ask again -----------------------------------------------------------

#[test]
fn no_mix_of_reasons_asks_one_thing_more_than_four_times() {
    let answers = [
        "652 03 7F 22 21",
        "652 03 7F 22 21 00 00 00 00",
        "652 04 62 A0 01 01",
        "652 04 62 A0 01 02",
        "652 04 62 A0 0",
        "652 03 7F 22 7F 00 00 00 00",
        "NO DATA",
        "BUFFER FULL",
    ];
    let mix = |mix: [&'static str; 3], config: &Config, opened: usize| {
        let (link, log) = logged(&[]);
        let link = Next(link, "22A001", mix.repeat(3));
        let _ = common::read_zones(config, Box::new(link), "bsi", Some("A001"));
        assert!(times(&log, "22A001") <= 4, "{mix:?}: {:?}", requests(&log));
        assert!(
            times(&log, "1003") <= opened,
            "{mix:?}: {:?}",
            requests(&log)
        );
    };
    let (shut, allowed) = (&psa(), &with_session(psa(), "bsi"));
    // A busy unit is waited for, so all of them wait side by side.
    std::thread::scope(|all| {
        for a in answers {
            for b in answers {
                for c in answers {
                    all.spawn(move || mix([a, b, c], shut, 0));
                    all.spawn(move || mix([a, b, c], allowed, 1));
                }
            }
        }
    });
}

/// A unit that asks for time and is then busy, again and again, gets half a minute in all.
#[test]
fn one_question_ends_in_time_whatever_the_unit_says() {
    let busy = "652 03 7F 22 21 00 00 00 00\r\r>";
    let mut link = Late::new(car(&[]));
    for nth in 1..=8 {
        link = link.answer("22A001", nth, busy);
    }
    let sent = link.sent();
    let _ = common::read_zones(&psa(), Box::new(link), "bsi", Some("A001"));
    assert_eq!(count(&sent, "22A001"), 4);
}

#[test]
fn a_session_command_is_sent_once() {
    for answer in [
        "652 02 50 03",
        "652 06 50 03 00 32 01 F4",
        "652 03 7F 10 21",
    ] {
        let (car, log) = logged(&[("1003", answer), ("1001", "652 02 50 01")]);
        let config = with_session(psa(), "bsi");
        common::read_zones(&config, car, "bsi", Some("B001")).unwrap();
        assert_eq!(times(&log, "1003"), 1, "{answer}");
        assert!(times(&log, "1001") <= 1, "{answer}");
    }
}

/// Only the identifiers of standard OBD answer a question to the whole car.
#[test]
fn a_stranger_that_answers_everybody_is_no_reason_to_ask_again() {
    for (command, answer) in [
        ("0100", "652 03 7F 01 21 00 00 00 00"),
        ("0100", "652 06 41 00 9E 3E 80 01"),
        ("010C", "652 03 7F 01 21 00 00 00 00"),
        ("03", "652 03 7F 03 21 00 00 00 00"),
        ("03", "652 02 43 00 00 00 00 00 00"),
    ] {
        let (car, log) = logged(&[(command, answer)]);
        let (mut elm, _) = Elm::start(car).unwrap();
        let bytes: Vec<u8> = command
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        let answer = elm.request(&Request::new(&bytes).unwrap());
        assert_eq!(answer, Err(ElmError::Mismatch), "{command}");
        assert_eq!(sent_after(&log, command), [""; 0], "{command}");
    }
}

/// It is still at work, and its answer would come on top of the next request.
#[test]
fn a_unit_that_asks_for_time_is_never_asked_again_however_it_was_damaged() {
    for wait in [
        "7E8 03 7F 01 78",
        "7E8 03 7F 78",
        "7E8 03 7F 1 78 00 00 00 00",
        "7E803 7F 01 78 00 00 00 00",
        "7E8 7F 01 78 00 00 00 00",
        "E8 03 7F 01 78 00 00 00 00",
        // behind the line of another unit, whose end is lost
        "7E8 03 7F 01 117E9 03 7F 01 78",
        "7E8 04 41 0C 1A F8 00 00 007E9 03 7F 01 78 00 00 00 00",
        "7E8 04 41 0C 1A F8 00 00 07E9 03 7F 01 78 00 00 00 00",
        "7E8 04 41 0C 1A F8 00 00 00 7E9 03 7F 01 78 00 00 00 00",
    ] {
        let (car, log) = logged(&[("010C", wait)]);
        let (mut elm, _) = Elm::start(car).unwrap();
        let answer = elm.request(&Request::current_data(0x0C));
        assert_eq!(times(&log, "010C"), 1, "{wait}: {answer:?}");
        assert_eq!(elm.lost(), Some(&*ElmError::Pending.to_string()), "{wait}");
    }
}

/// The adapter lost the line end between a frame and its own words.
#[test]
fn words_of_the_adapter_glued_to_a_frame_do_not_hide_it() {
    for answer in [
        "652 03 7F 22 78NO DATA",
        "652 03 7F 22 78 00 00 00 00BUFFER FULL",
        "652 04 62 A0 02 01 00 00 00NO DATA",
        "653 04 62 A0 01 01 00 00 00NO DATA",
        "652 03 7F 22 78N",
    ] {
        let (car, log) = logged(&[("22A001", answer)]);
        let zones = common::read_zones(&psa(), car, "bsi", None).unwrap();
        assert!(!zones.zones[0].ok, "{answer}");
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{answer}");
    }
}

// ---- a second answer to a value ------------------------------------------------------------------------

const RPM: (&str, &str) = ("010C", "7E8 04 41 0C 1A F8 00 00 00");
const SPEED_AND_RPM: (&str, &str) = (
    "010D",
    "7E8 04 41 0C 00 00 00 00 00\r7E8 03 41 0D 00 00 00 00 00",
);

#[test]
fn a_live_value_that_was_answered_twice_is_not_given() {
    let names = ["rpm".to_owned(), "vehicle_speed".to_owned()];
    let live = read::live(&psa(), car(&[RPM, SPEED_AND_RPM]), &names, 1).unwrap();
    assert_eq!(
        (live.readings[0].state, live.readings[0].mean),
        ("error", None)
    );
    let reason = live.readings[0].reason.as_deref().unwrap();
    assert!(reason.contains("two answers"), "{reason}");
    // The same behind the last question, in pieces.
    let link = Late::new(car(&[RPM]));
    let link =
        link.behind("010C", 1, 50, "7E8 04 41 0")
            .behind("010C", 1, 90, "C 00 00 00 00 00\r\r>");
    let live = read::live(&psa(), Box::new(link), &rpm(), 1).unwrap();
    assert_eq!(live.readings[0].mean, None);
    // Without a space, or without the name of the unit.
    for late in ["7E8 04 410C 00 00 00 00 00", "41 0C 00 00"] {
        let link = Late::new(car(&[RPM])).behind("010C", 1, 50, &format!("{late}\r\r>"));
        let live = read::live(&psa(), Box::new(link), &rpm(), 1).unwrap();
        assert_eq!(live.readings[0].mean, None, "{late}");
    }
}

/// The first line of the car ran together with the second one, and the third answer says nothing. Nobody knows
/// then what the engine unit offers.
#[test]
fn two_lists_of_what_a_unit_offers_that_differ_are_not_one() {
    let (with, without) = ("06 41 00 00 10 00 00 00", "06 41 00 80 00 00 00 00");
    let (with_cut, without_cut) = ("06 41 00 00 10 00 01", "06 41 00 00 00 00 01");
    for (engine, other, joined) in [
        (with, without, "7E8 06 41 00 80 00 00 00 00"),
        (with_cut, without_cut, "7E8 06 41 00 00 00 00 01"),
        (without, with, "7E9 06 41 00 80 00 00 00 00"),
    ] {
        for third in ["NO DATA", "X"] {
            let link = Late::new(car(&[("0100", third), RPM]))
                .answer("0100", 1, &format!("7E8 {engine}\r7E9 {other}\r\r>"))
                .answer("0100", 2, &format!("{joined}\r\r>"));
            let live = read::live(&psa(), Box::new(link), &rpm(), 1).unwrap();
            let rpm = &live.readings[0];
            assert_ne!(
                rpm.state, "unsupported",
                "{joined} {third}: {:?}",
                rpm.reason
            );
        }
    }
    // The next one decides.
    let both = format!("7E8 {with}\r7E9 {without}");
    let link = Late::new(car(&[("0100", &both), RPM]));
    let link = link.answer("0100", 2, &format!("7E8 {without}\r\r>"));
    let live = read::live(&psa(), Box::new(link), &rpm(), 1).unwrap();
    assert_eq!(live.readings[0].mean, Some(1726.0));
}

/// The end of one line and the beginning of the next are lost, also with identifiers of 29 bits.
#[test]
fn an_answer_joined_to_the_one_before_it_is_seen() {
    let volvo = config("volvo-spa", None);
    for (id, filler, joined) in [
        ("1F 40 2E 80", " 00 00 00", ""),
        ("1F 40 2E 80", "", ""),
        ("1F 40 2E 80", "", " "),
        ("1F402E80", " 00 00 00", ""),
        ("1F402E80", "", ""),
        ("1F402E80", "", " "),
        ("1F402E80", "", "\r"),
    ] {
        let line = |data: &str| format!("{id} 04 62 F1 {data}{filler}");
        let both = format!("{}{joined}{}\r\r>", line("2A 42"), line("20 45"));
        let link = Late::new(car(&[
            ("22F120", &line("20 41")),
            ("22F12A", &line("2A 42")),
        ]));
        let link = link.answer("22F12A", 1, &both);
        let found = read::identify(&volvo, Box::new(link), "cem", true).unwrap();
        let one = found
            .identifiers
            .iter()
            .find(|one| one.id == "F120")
            .unwrap();
        assert!(!one.ok && !found.complete, "{both:?}: {:?}", one.raw);
    }
}

fn full(misbehave: &[(&str, &str)], modules: &[&str]) -> Value {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    let mut open = || Ok(car(misbehave) as Box<dyn Transport>);
    let full = read::full_read(&psa(), &modules, &mut open, &mut |_| Ok(())).unwrap();
    serde_json::to_value(&full).unwrap()
}

#[test]
fn a_full_reading_does_not_keep_a_value_that_was_answered_twice() {
    // In the same part, and in one that was already written down.
    let light = (
        "0104",
        "7E8 06 41 01 00 07 65 04 00\r7E8 03 41 04 40 00 00 00 00",
    );
    for (second, part, id) in [
        (SPEED_AND_RPM, "live", "0C"),
        (light, "warning_light", "01"),
    ] {
        let full = full(&[RPM, second], &[]);
        let replies = full[part]["data"].as_array().unwrap();
        let one = replies.iter().find(|one| one["id"] == id).unwrap();
        assert!(one["raw"].is_null() && one["meaning"].is_null(), "{one}");
        assert!(
            one["reason"].as_str().unwrap().contains("two answers"),
            "{one}"
        );
        assert_eq!(full[part]["state"], "incomplete");
        assert!(full["vehicle"]["state"] == "whole", "{}", full["vehicle"]);
    }
}

#[test]
fn a_unit_that_is_heard_late_is_named_by_status() {
    let first = "7E8 06 41 00 9E 3E 80 01 00\r\r>";
    let link = Late::new(car(&[])).answer("0100", 1, first);
    let link = link.behind("0100", 1, 100, "7E9 06 41 00 80 00 00 00 00\r\r>");
    let status = read::status(&psa(), Box::new(link)).unwrap();
    assert!(!status.car_answers, "{:?}", status.control_units);
    assert_eq!(status.control_units, ["7E8", "7E9"]);
}

// ---- setting an adapter up --------------------------------------------------------------------------------

/// The pieces in which a real iCar Pro 2S answers: it repeats the first two commands, takes a second for its
/// reset, and sends each prompt on its own.
#[test]
fn an_adapter_that_answers_in_its_own_pieces_is_set_up() {
    let link = Late::new(car(&[]))
        .answer("ATZ", 1, "ATZ\r")
        .behind("ATZ", 1, 1100, "\r\rELM327 v2.3\r\r")
        .behind("ATZ", 1, 1120, ">")
        .answer("ATE0", 1, "ATE0\rOK\r\r")
        .behind("ATE0", 1, 30, ">")
        .answer("ATSP6", 1, "OK\r\r")
        .behind("ATSP6", 1, 30, ">");
    let status = read::status(&psa(), Box::new(link)).unwrap();
    assert!(
        status.adapter == "ELM327 v2.3" && status.car_answers,
        "{:?}",
        status.car_reason
    );
}

#[test]
fn harmless_lines_beside_ok_are_not_an_error() {
    for (command, answer) in [
        ("ATSP6", "SEARCHING...\rOK\r\r>"),
        ("ATSP6", "SEARCHING...OK\r\r>"),
        ("ATL0", "ATL0\rOK\r\r>"),
        ("ATL0", "\r\r>\r\nATL0\r\nOK\r\n\r\n>"),
        ("ATS1", "\r\rOK\r\r>\r>"),
        ("ATS1", ">OK\r\r>"),
        ("ATSP6", "BUS INIT: OK\rOK\r\r>"),
        ("ATSP6", "AT SP 6\rok\r\r>"),
        ("ATL0", "ATL0OK\r\r>"),
        ("0100", "\r\r>7E8 06 41 00 9E 3E 80 01 00\r\r>"),
        ("0100", "SEARCHING...\r\r7E8 06 41 00 9E 3E 80 01 00\r\r>"),
    ] {
        let link = Late::new(car(&[])).answer(command, 1, answer);
        let status = read::status(&psa(), Box::new(link));
        let status = status.unwrap_or_else(|e| panic!("{command} {answer:?}: {e}"));
        assert!(
            status.car_answers,
            "{command} {answer:?}: {:?}",
            status.car_reason
        );
    }
    // One echo may be on its way when it is switched off. A later one means a restart, and what a car says
    // is not harmless, however damaged it is.
    for (command, answer) in [
        ("ATSP6", "ATSP6\rOK\r\r>"),
        ("ATSP6", "E8 02 43 00 00 00\rOK\r\r>"),
        ("ATL0", "7E8 02 43 00 00 00 00 00 00\rOK\r\r>"),
        ("ATL0", "OK\r\r>7E8 02 43 00 00 00 00 00 00"),
    ] {
        let link = Late::new(car(&[])).answer(command, 1, answer);
        let sent = link.sent();
        assert!(
            read::status(&psa(), Box::new(link)).is_err(),
            "{command} {answer:?}"
        );
        assert_eq!(sent.lock().unwrap().last().unwrap().1, command);
    }
}

/// The two that set how long the adapter waits. Without them a slow unit may count as silent, which is an
/// error and never "no codes".
#[test]
fn an_adapter_without_a_setting_for_its_waiting_is_used_and_that_is_said() {
    for refused in [&["ATAT0"][..], &["ATSTFF"], &["ATAT0", "ATSTFF"]] {
        let answers: Vec<(&str, &str)> = refused.iter().map(|command| (*command, "?")).collect();
        let faults = read::faults(&psa(), car(&answers)).unwrap();
        assert_eq!(
            faults.stored.codes.as_deref(),
            Some(&["P0171".to_owned()][..])
        );
        let module = read::module_faults(&psa(), car(&answers), "abs").unwrap();
        let zones = common::read_zones(&psa(), car(&answers), "bsi", Some("A001")).unwrap();
        let found = read::identify(&psa(), car(&answers), "ivi", false).unwrap();
        let mut open = || Ok(car(&answers) as Box<dyn Transport>);
        let report = read::test_report(&psa(), read::About::default(), &[], &mut open).unwrap();
        let report = serde_json::to_string(&report.checks).unwrap();
        let full = full(&answers, &[]);
        let full = full["adapter"].to_string();
        for command in refused {
            for notes in [&faults.notes, &module.notes, &zones.notes, &found.notes] {
                assert!(
                    notes.iter().any(|note| note.contains(command)),
                    "{command}: {notes:?}"
                );
            }
            assert!(report.contains(command), "{command}: {report}");
            assert!(full.contains(command), "{command}: {full}");
        }
    }
}

/// Without the filter an adapter may show nothing of a module, or everything on the bus.
#[test]
fn a_module_is_not_asked_by_an_adapter_that_cannot_listen_to_it() {
    let (car, log) = logged(&[("ATCRA 644", "?")]);
    let error = read::module_faults(&psa(), car, "airbag").err().unwrap();
    assert!(
        error.contains("ATCRA 644") && error.contains("not asked"),
        "{error}"
    );
    assert_eq!(requests(&log), [""; 0]);
    let volvo = config("volvo-spa", None);
    let (car, log) = logged(&[("ATCRA 1F402E80", "?")]);
    assert!(read::identify(&volvo, car, "cem", false).is_err());
    assert_eq!(requests(&log), [""; 0]);
}

// ---- reasons in what is said at the end ---------------------------------------------------------------------

#[test]
fn a_summary_keeps_the_reason_why_there_is_nothing() {
    let refused: Vec<(String, &str)> = [
        "A001", "A002", "A003", "A004", "A005", "B001", "B002", "B003", "B004",
    ]
    .iter()
    .map(|id| (format!("22{id}"), "652 03 7F 22 31 00 00 00 00"))
    .collect();
    let refused: Vec<(&str, &str)> = refused
        .iter()
        .map(|(ask, answer)| (&ask[..], *answer))
        .collect();
    let dir = common::scratch("reasons");
    let error = read::save_backup(&psa(), car(&refused), "bsi", &dir)
        .err()
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(error.contains("not available"), "{error}");

    // One of the identifiers came twice, with two values.
    let volvo = config("volvo-spa", None);
    let first = ("22F120", "1F 40 2E 80 04 62 F1 20 41 00 00 00");
    let late = "1F 40 2E 80 04 62 F1 20 42 00 00 00\r1F 40 2E 80 04 62 F1 2A 41 00 00 00";
    let mut open = || Ok(car(&[first, ("22F12A", late)]) as Box<dyn Transport>);
    let modules = ["cem".to_owned()];
    let report = read::test_report(&volvo, read::About::default(), &modules, &mut open).unwrap();
    let check = report
        .checks
        .iter()
        .find(|check| check.what == "module cem")
        .unwrap();
    assert!(
        check.detail.contains("F120") && check.detail.contains("two answers"),
        "{}",
        check.detail
    );
}

#[test]
fn a_value_of_the_engine_unit_alone_needs_its_sender() {
    let (mut elm, _) = Elm::start(car(&[("010C", "7E9 04 41 0C 1A F8 00 00 00")])).unwrap();
    let answer = elm.request_from(ENGINE, &Request::current_data(0x0C));
    assert_eq!(answer, Err(ElmError::Mismatch));
    let (mut elm, _) = Elm::start(car(&[("22A001", "652 04 62 A0 01 01 00 00 00")])).unwrap();
    assert!(
        elm.request_from(BODY, &Request::read_identifier(0xA001))
            .is_ok()
    );
}
