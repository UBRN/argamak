//! What goes wrong between the car and the program: bytes lost on the way,
//! adapters that restart or answer something else, and units that are busy.

use argamak::elm::{Elm, ElmError, parse_reply};
use argamak::guard::Request;
use argamak::obd::decode_codes;
use argamak::ops::{self, Config};
use argamak::profile;
use argamak::sim::Simulator;
use argamak::transport::CanId;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn config() -> Config {
    Config {
        port: None,
        ble: None,
        profile: profile::load("psa-aee2010").unwrap(),
        zones_dir: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zones")),
        definitions: None,
    }
}

type Log = Arc<Mutex<Vec<String>>>;

fn car(misbehave: &[(&str, &str)]) -> (Box<Simulator>, Log) {
    let mut car = Simulator::new();
    for (command, reply) in misbehave {
        car.answer(command, reply);
    }
    let log = car.log();
    (Box::new(car), log)
}

fn sent_after(log: &Log, command: &str) -> Vec<String> {
    let log = log.lock().unwrap();
    let at = log.iter().position(|c| c == command).expect("command sent");
    log[at + 1..].to_vec()
}

fn times(log: &Log, command: &str) -> usize {
    log.lock().unwrap().iter().filter(|c| *c == command).count()
}

fn zone(car: Box<Simulator>, id: Option<&str>) -> Result<ops::Zones, String> {
    let config = config();
    let plan = ops::plan_zones(&config, "bsi", id)?;
    ops::read_zones(&config, car, plan, false)
}

// ---- bytes lost on the way -----------------------------------------------------------

/// The codes of every unit that gave a whole list; `None` when anything is wrong
/// or a unit is missing.
fn whole_lists(text: &str, units: usize) -> Option<Vec<(CanId, Vec<String>)>> {
    let replies = parse_reply(text, false).ok()?;
    if replies.len() != units {
        return None;
    }
    replies
        .into_iter()
        .map(|(id, reply)| {
            let [message] = &reply.ok()?[..] else {
                return None;
            };
            Some((id, decode_codes(message).ok()?))
        })
        .collect()
}

#[test]
fn a_lost_run_of_characters_never_changes_a_code_list() {
    let cases = [
        ("7E8 06 43 02 01 71 04 20 00 \r\r", 1),
        (
            "7E8 06 43 02 01 71 04 20 00 \r7E9 04 43 01 03 00 00 00 00 \r\r",
            2,
        ),
        (
            "7E8 10 08 43 03 01 71 03 00 \r7E8 21 04 20 00 00 00 00 00 \r\
             7E9 02 43 00 00 00 00 00 00 \r\r",
            2,
        ),
    ];
    for (text, units) in cases {
        let original = whole_lists(text, units).expect("the reply is whole");
        for length in 1..30 {
            for start in 0..=text.len() - length {
                let cut = format!("{}{}", &text[..start], &text[start + length..]);
                let got = whole_lists(&cut, units);
                assert!(got.is_none() || got.as_ref() == Some(&original), "{cut:?}");
            }
        }
    }
}

#[test]
fn standard_frames_are_full_and_others_are_full_or_cut_to_their_length() {
    let one = |text: &str| {
        parse_reply(text, false)
            .unwrap()
            .into_values()
            .next()
            .unwrap()
    };
    for short in [
        "7E8 02 43 00",
        "7E8 10 08 43 03 01 71 03 00\r7E8 21 04 20",
        // neither full nor cut to the length: a byte is missing or extra
        "652 04 62 A0 01 01 00",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47 00",
    ] {
        assert_eq!(one(short), Err(ElmError::Truncated), "{short:?}");
    }
    for whole in [
        "7E8 02 43 00 00 00 00 00 00",
        "652 04 62 A0 01 01",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47",
    ] {
        assert!(one(whole).is_ok(), "{whole:?}");
    }
}

#[test]
fn a_car_that_counts_padding_into_the_length_is_still_read() {
    let clio = [
        ("0100", "7E8 07 41 00 9E 3E 80 01 AA"),
        ("010C", "7E8 05 41 0C 1A F8 AA 00 00"),
    ];
    let (car, _) = self::car(&clio);
    assert!(ops::faults(&config(), car).unwrap().stored.ok);
    let (car, _) = self::car(&clio);
    let live = ops::live(&config(), car, &["rpm".to_owned()], 2).unwrap();
    assert_eq!(live.readings[0].mean, Some(1726.0));

    // A tail that is not filler leaves open which bytes are the value.
    let (car, _) = self::car(&[("010C", "7E8 05 41 0C 1A F8 12 00 00")]);
    let live = ops::live(&config(), car, &["rpm".to_owned()], 2).unwrap();
    assert_eq!(live.readings[0].mean, None);
}

// ---- an adapter that restarted ----------------------------------------------------------

#[test]
fn echo_or_missing_headers_mean_the_adapter_restarted() {
    for reply in [
        "22A001\r62 A0 01 01",
        "22A001\rNO DATA",
        "62 A0 01 01",
        "7F 22 31",
        "00A\r0: 62 A0 01 54 45 53\r1: 54 30 30 30",
    ] {
        let (car, log) = self::car(&[("22A001", reply)]);
        let _ = zone(car, None);
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{reply:?}");
    }
    let (car, log) = self::car(&[("03", "43 00")]);
    let faults = ops::faults(&config(), car).unwrap();
    assert!(faults.stored.reason.unwrap().contains("restarted"));
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

#[test]
fn a_mismatched_or_empty_reply_ends_the_connection() {
    for reply in [
        "652 04 62 A0 01 00",
        "653 04 62 A0 02 00",
        "652 03 62 A0 02",
        "",
    ] {
        let (car, log) = self::car(&[("22A002", reply)]);
        let zones = zone(car, None).unwrap();
        assert!(!zones.complete, "{reply:?}");
        assert_eq!(sent_after(&log, "22A002"), [""; 0], "{reply:?}");
    }
    let (car, log) = self::car(&[("010C", "")]);
    let (mut elm, _) = Elm::start(car).unwrap();
    let rpm = Request::current_data(0x0C);
    assert_eq!(elm.request(&rpm), Err(ElmError::Empty));
    assert_eq!(elm.request(&rpm), Err(ElmError::Dead));
    assert_eq!(sent_after(&log, "010C"), [""; 0]);
}

#[test]
fn a_clone_that_does_not_call_itself_elm327_is_named_as_the_cause() {
    let (car, _) = self::car(&[("ATZ", "OBDII v1.5")]);
    let error = ops::status(&config(), car).err().unwrap();
    assert!(
        error.contains("did not identify itself as an ELM327"),
        "{error}"
    );
    assert!(!error.contains("v1.5"), "{error}");
}

// ---- a busy unit ------------------------------------------------------------------------

const BUSY: &str = "652 03 7F 22 21";

#[test]
fn a_busy_unit_is_asked_again() {
    let (mut car, log) = self::car(&[]);
    car.answer_first("22A001", BUSY);
    assert!(zone(car, Some("A001")).unwrap().zones[0].ok);
    assert_eq!(times(&log, "22A001"), 2);
}

#[test]
fn a_unit_that_stays_busy_is_asked_four_times_at_most() {
    let (car, log) = self::car(&[("22A001", BUSY)]);
    let zones = zone(car, Some("A001")).unwrap();
    let reason = zones.zones[0].reason.as_deref().unwrap();
    assert!(reason.contains("busy"), "{reason}");
    assert_eq!(times(&log, "22A001"), 4);
}

#[test]
fn busy_followed_by_the_answer_is_an_answer() {
    let reply = format!("{BUSY}\r652 04 62 A0 01 01");
    let (car, log) = self::car(&[("22A001", &reply)]);
    let zones = zone(car, Some("A001")).unwrap();
    assert_eq!(zones.zones[0].raw.as_deref(), Some("01"));
    assert_eq!(times(&log, "22A001"), 1);

    let reply = format!("{BUSY}\r652 03 7F 22 31");
    let (car, _) = self::car(&[("22A001", &reply)]);
    let (mut elm, _) = Elm::start(car).unwrap();
    let answers = elm.request(&Request::read_identifier(0xA001)).unwrap();
    // no header was set up, so the script alone decides who answers
    let answer = answers.into_values().next().unwrap();
    assert_eq!(answer, Err(ElmError::Negative(0x31)));
}

#[test]
fn an_answer_already_given_survives_the_retry_for_a_busy_unit() {
    let (mut car, log) = self::car(&[("03", "7E8 02 43 00 00 00 00 00 00")]);
    car.answer_first(
        "03",
        "7E8 04 43 01 01 71 00 00 00\r7E9 03 7F 03 21 00 00 00 00",
    );
    let (mut elm, _) = Elm::start(car).unwrap();
    let answers = elm.request(&Request::stored_codes()).unwrap();
    assert_eq!(
        answers[&CanId::standard(0x7E8)],
        Ok(vec![0x43, 0x01, 0x01, 0x71])
    );
    assert_eq!(
        answers[&CanId::standard(0x7E9)],
        Err(ElmError::Negative(0x21))
    );
    assert_eq!(times(&log, "03"), 4);
}

#[test]
fn a_silent_part_behind_a_module_has_words() {
    let (car, _) = self::car(&[("22A001", "652 03 7F 22 25")]);
    let zones = zone(car, Some("A001")).unwrap();
    let reason = zones.zones[0].reason.as_deref().unwrap();
    assert!(reason.contains("behind the module"), "{reason}");
}

#[test]
fn the_adapter_waits_longer_for_fault_codes() {
    let (car, log) = self::car(&[]);
    ops::faults(&config(), car).unwrap();
    let log = log.lock().unwrap();
    let at = |wanted: &str| log.iter().position(|c| c == wanted);
    for setting in ["ATAT0", "ATSTFF"] {
        assert!(
            at(setting).is_some_and(|set| set < at("03").unwrap()),
            "{log:?}"
        );
        assert_eq!(log.iter().filter(|c| *c == setting).count(), 1);
    }
}
