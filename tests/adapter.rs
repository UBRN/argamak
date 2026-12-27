//! What goes wrong between the car and the program: bytes lost on the way,
//! adapters that restart or answer something else, and units that are busy.

mod common;

use argamak::car::{Elm, ElmError, Request, decode_codes, parse_reply};
use argamak::knowledge::CanId;
use argamak::link::sim::Simulator;
use argamak::read;
use common::{logged as car, psa, sent_after, times};

fn zone(car: Box<Simulator>, id: Option<&str>) -> Result<read::Zones, String> {
    common::read_zones(&psa(), car, "bsi", id)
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
fn one_reply_on_its_own_proves_only_full_frames() {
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
        // cut to the length, or filled and then damaged
        "652 04 62 A0 01 00",
        "652 04 62 A0 01 1A",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 40",
        // a byte that came twice, or a filler that nobody has seen
        "652 06 62 A0 01 41 42 43 43",
        // neither full nor cut to the length: a byte is missing or extra
        "652 04 62 A0 01 01 00",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47 00",
    ] {
        assert_eq!(one(short), Err(ElmError::Truncated), "{short:?}");
    }
    for whole in [
        "7E8 02 43 00 00 00 00 00 00",
        "652 04 62 A0 01 01 AA AA AA",
        // Nothing that is filled ends like that.
        "652 04 62 A0 01 01",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47",
        "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47 00 00 00",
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
    assert!(read::faults(&psa(), car).unwrap().stored.ok);
    let (car, _) = self::car(&clio);
    let live = read::live(&psa(), car, &["rpm".to_owned()], 2).unwrap();
    assert_eq!(live.readings[0].mean, Some(1726.0));

    // A tail that is not filler leaves open which bytes are the value.
    let (car, _) = self::car(&[("010C", "7E8 05 41 0C 1A F8 12 00 00")]);
    let live = read::live(&psa(), car, &["rpm".to_owned()], 2).unwrap();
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
    let faults = read::faults(&psa(), car).unwrap();
    assert!(faults.stored.reason.unwrap().contains("restarted"));
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

/// A lost line end joins the answer to the echo. After a restart no request would go to the unit it is for.
#[test]
fn an_echo_that_ran_together_with_the_answer_is_one_too() {
    for (command, reply) in [
        ("ATSTFF", "ATSTFFOK"),
        ("ATSTFF", "ATSTFF OK"),
        ("ATSTFF", "ATSTFF\rOK"),
        ("ATCRA 644", "ATCRA 644OK"),
        ("ATCRA 644", "ATCRA 644 OK"),
        ("ATH1", "ATH1OK"),
    ] {
        let (car, log) = self::car(&[(command, reply)]);
        let error = read::module_faults(&psa(), car, "airbag").err().unwrap();
        assert!(error.contains("restarted"), "{reply:?}: {error}");
        assert_eq!(sent_after(&log, command), [""; 0], "{reply:?}");
    }
    for reply in ["22A00162 A0 01 01", "22A001652 04 62 A0 01 01 00 00 00"] {
        let (car, log) = self::car(&[("22A001", reply)]);
        let zones = zone(car, None);
        assert!(zones.is_err() || !zones.unwrap().zones[0].ok, "{reply:?}");
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{reply:?}");
    }
    // The name of the unit is lost, and its line begins like the request.
    let (mut car, _) = self::car(&[("03", "7E8 04 43 01 01 71 00 00 00")]);
    car.answer_first("03", "03 7F 03 11 00 00 00 00");
    let stored = read::faults(&psa(), car).unwrap().stored;
    assert_eq!(stored.codes.as_deref(), Some(&["P0171".to_owned()][..]));
}

#[test]
fn a_mismatched_or_empty_reply_ends_the_connection() {
    for reply in [
        "652 04 62 A0 01 00 00 00 00",
        "653 04 62 A0 02 00 00 00 00",
        "652 03 62 A0 02 00 00 00 00",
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
    assert_eq!(
        elm.request(&rpm),
        Err(ElmError::Dead(ElmError::Empty.to_string()))
    );
    assert_eq!(sent_after(&log, "010C"), [""; 0]);
}

#[test]
fn a_clone_that_does_not_call_itself_elm327_is_named_as_the_cause() {
    let (car, _) = self::car(&[("ATZ", "OBDII v1.5")]);
    let error = read::status(&psa(), car).err().unwrap();
    assert!(
        error.contains("did not identify itself as an ELM327"),
        "{error}"
    );
    assert!(!error.contains("v1.5"), "{error}");
}

// ---- a busy unit ------------------------------------------------------------------------

const BUSY: &str = "652 03 7F 22 21 00 00 00 00";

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
fn a_value_or_a_refusal_right_behind_busy_is_asked_for_again() {
    for behind in ["04 62 A0 01 07 00 00 00", "03 7F 22 31 00 00 00 00"] {
        let (mut car, log) = self::car(&[]);
        car.answer_first("22A001", &format!("{BUSY}\r652 {behind}"));
        let zones = zone(car, Some("A001")).unwrap();
        assert_eq!(zones.zones[0].raw.as_deref(), Some("01"));
        assert_eq!(times(&log, "22A001"), 2);
    }
}

#[test]
fn an_answer_already_given_survives_the_retry_for_a_busy_unit() {
    let both = "7E8 06 49 00 54 40 00 00 00\r7E9 03 7F 09 21 00 00 00 00";
    // The first unit says nothing more after its answer.
    let (mut car, log) = self::car(&[("0900", "7E9 03 7F 09 21 00 00 00 00")]);
    car.answer_first("0900", both);
    let (mut elm, _) = Elm::start(car).unwrap();
    elm.request(&Request::current_data(0x00)).unwrap();
    let answers = elm.request(&Request::vehicle_info(0x00)).unwrap();
    assert_eq!(
        answers[&CanId::standard(0x7E8)],
        Ok(vec![0x49, 0x00, 0x54, 0x40, 0x00, 0x00])
    );
    assert_eq!(
        answers[&CanId::standard(0x7E9)],
        Err(ElmError::Negative(0x21))
    );
    assert_eq!(times(&log, "0900"), 4);
}

#[test]
fn a_silent_part_behind_a_module_has_words() {
    let (car, _) = self::car(&[("22A001", "652 03 7F 22 25 00 00 00 00")]);
    let zones = zone(car, Some("A001")).unwrap();
    let reason = zones.zones[0].reason.as_deref().unwrap();
    assert!(reason.contains("behind the module"), "{reason}");
}

#[test]
fn the_adapter_waits_longer_for_fault_codes() {
    let (car, log) = self::car(&[]);
    read::faults(&psa(), car).unwrap();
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

// ---- cars that do not fill their frames --------------------------------------------

/// Two units that end each frame where the message ends.
const UNFILLED: [(&str, &str); 4] = [
    ("0100", "7E8 06 41 00 BE 3E B8 11\r7E9 06 41 00 80 00 00 01"),
    ("03", "7E8 04 43 01 01 71\r7E9 02 43 00"),
    ("07", "7E8 02 47 00\r7E9 02 47 00"),
    ("0A", "7E8 02 4A 00\r7E9 02 4A 00"),
];

#[test]
fn a_car_that_never_fills_its_frames_is_read() {
    let (car, log) = car(&UNFILLED);
    let faults = read::faults(&psa(), car).unwrap();
    assert_eq!(
        faults.stored.codes.as_deref(),
        Some(&["P0171".to_owned()][..])
    );
    assert!(faults.stored.ok && faults.pending.ok && faults.permanent.ok);
    assert_eq!(times(&log, "0100"), 2, "the second answer proves the first");
}

#[test]
fn a_frame_that_was_short_once_does_not_make_shorter_ones_good() {
    // The first answer loses its last byte, and the code list a byte in the middle.
    let mut car = Simulator::new();
    car.answer_first("0100", "7E8 06 41 00 9E 3E 80 01");
    car.answer_first("03", "7E8 06 43 02 71 04 20 00");
    car.answer("03", "7E8 06 43 02 01 71 04 20 00");
    let faults = read::faults(&psa(), Box::new(car)).unwrap();
    assert!(faults.stored.ok && faults.pending.ok);
    assert_eq!(faults.stored.codes.unwrap(), ["P0171", "P0420"]);

    // One that loses the same byte every time is not read at all: the unit fills its frames.
    let mut car = Simulator::new();
    car.answer_first("0100", "7E8 06 41 00 9E 3E 80 01");
    car.answer("03", "7E8 06 43 02 71 04 20 00");
    let faults = read::faults(&psa(), Box::new(car)).unwrap();
    assert!(!faults.stored.ok && faults.stored.codes.is_none());
    assert!(faults.pending.ok);
}

#[test]
fn a_unit_that_does_not_fill_its_frames_is_known_after_a_busy_answer_or_a_late_start() {
    // The gearbox is busy at first and then answers.
    let (mut late, _) = car(&UNFILLED);
    late.answer_first("0100", "7E8 06 41 00 BE 3E B8 11\r7E9 03 7F 01 21");
    let faults = read::faults(&psa(), late).unwrap();
    assert!(faults.stored.ok, "{:?}", faults.stored.reason);
    assert!(faults.pending.ok && faults.permanent.ok);

    // It does not answer the first question at all.
    let mut silent = UNFILLED;
    silent[0].1 = "7E8 06 41 00 BE 3E B8 11";
    let faults = read::faults(&psa(), car(&silent).0).unwrap();
    assert!(faults.stored.ok, "{:?}", faults.stored.reason);
}

#[test]
fn a_frame_that_lost_a_byte_is_noticed_in_a_unit_that_fills_its_frames() {
    // The unit sent 11 22 33 and filled the frame; the 22 was lost on the way.
    let (mut car, _) = car(&[("22A003", "652 06 62 A0 03 11 22 33 00")]);
    car.answer_first("22A003", "652 06 62 A0 03 11 33 00");
    let zones = zone(car, Some("A003")).unwrap();
    assert_eq!(zones.zones[0].raw.as_deref(), Some("11 22 33"));

    // Lost every time: the zones before it show that the unit fills such frames.
    let (car, _) = self::car(&[("22A003", "652 06 62 A0 03 11 33 00")]);
    let zones = self::zone(car, None).unwrap();
    let damaged = zones.zones.iter().find(|zone| zone.zone == "A003").unwrap();
    assert!(!damaged.ok, "{:?}", damaged.raw);
}
