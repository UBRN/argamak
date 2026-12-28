//! What a full reading says fits together: its parts do not contradict each other, and what a car cannot
//! mean is not given a meaning. Every test also says what a healthy car gives.

mod common;

use argamak::read::{self, FullRead};
use common::late::{
    LIST, Late, NONE, P0171, Times, clean_with, count, end, full_with, one_by_one, value,
};
use common::psa;
use serde_json::{Value, json};

/// What the adapter shows for one message of a unit, with its frames filled up.
fn message(unit: &str, bytes: &[u8]) -> String {
    let line = |start: &[u8], data: &[u8]| {
        let mut frame = [start, data].concat();
        frame.resize(8, 0);
        let pairs: Vec<String> = frame.iter().map(|b| format!("{b:02X}")).collect();
        format!("{unit} {}", pairs.join(" "))
    };
    let length = bytes.len() as u8;
    if length <= 7 {
        return line(&[length], bytes);
    }
    let mut lines = vec![line(&[0x10, length], &bytes[..6])];
    let rest = bytes[6..].chunks(7).zip(1..);
    lines.extend(rest.map(|(part, number)| line(&[0x20 | number], part)));
    lines.join("\r")
}

fn full(answers: &[(&str, &str)]) -> Value {
    full_with(vec![clean_with(answers)], &[])
}

fn says(value: &Value, part: &str) -> bool {
    value.as_str().is_some_and(|text| text.contains(part))
}

/// What one unit answered to one request in a part.
fn one<'a>(full: &'a Value, part: &str, unit: &str, id: &str) -> &'a Value {
    let mut replies = full[part]["data"].as_array().unwrap().iter();
    let found = replies.find(|one| one["control_unit"] == unit && one["id"] == id);
    found.unwrap_or_else(|| panic!("{part} has no {id} of {unit}: {}", full[part]))
}

// ---- the warning light counts the stored codes ---------------------------------------------------

/// The state of the light and the self-tests, with so many confirmed codes.
fn light(unit: &str, codes: u8) -> String {
    let lamp = if codes > 0 { 0x80 } else { 0 };
    message(unit, &[0x41, 0x01, lamp | codes, 0x07, 0x65, 0x04])
}

const BOTH: &str = "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 00 00";

#[test]
fn a_list_of_stored_codes_with_another_number_than_the_unit_counts_is_not_known() {
    for (list, counted, codes, has) in [
        (NONE, 1, Value::Null, "0"),
        (P0171, 0, json!(["P0171"]), "1"),
        (P0171, 2, json!(["P0171"]), "1"),
    ] {
        let full = full(&[("03", list), ("0101", &light("7E8", counted))]);
        let stored = &full["faults"]["data"]["stored"];
        assert_eq!(stored["ok"], false, "{stored}");
        assert_eq!(stored["codes"], codes, "{stored}");
        assert_eq!(stored["seen_once"], json!([]), "no code is made up");
        let reason = "7E8: its list and what it counts beside its warning light do not fit";
        assert!(says(&stored["reason"], reason), "{stored}");
        assert!(says(
            &stored["reason"],
            &format!("{has} and {counted} codes")
        ));
        assert_eq!(full["faults"]["state"], "incomplete");
        // The other lists are not counted there, and what the unit counts is shown as it came.
        assert_eq!(full["faults"]["data"]["pending"]["ok"], true);
        let shown = &one(&full, "warning_light", "7E8", "01")["meaning"];
        assert_eq!(shown["codes"], counted, "{shown}");
    }
}

#[test]
fn a_list_with_as_many_codes_as_the_unit_counts_is_whole() {
    // Two faults of one unit can have the same code.
    let twice = "7E8 06 43 02 01 71 01 71 00";
    for (list, counted) in [(NONE, 0), (P0171, 1), (twice, 2)] {
        let full = full(&[("03", list), ("0101", &light("7E8", counted))]);
        assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
        assert_eq!(full["warning_light"]["state"], "whole");
    }
}

#[test]
fn each_unit_counts_its_own_codes() {
    let lists = format!("{P0171}\r7E9 02 43 00 00 00 00 00 00");
    let none = |service: &str| {
        let of = |unit: &str| format!("{unit} 02 {service} 00 00 00 00 00 00");
        format!("{}\r{}", of("7E8"), of("7E9"))
    };
    let read = |engine: u8, gearbox: u8| {
        let counts = format!("{}\r{}", light("7E8", engine), light("7E9", gearbox));
        full(&[
            ("0100", BOTH),
            ("03", &lists),
            ("07", &none("47")),
            ("0A", &none("4A")),
            ("0101", &counts),
        ])
    };
    let healthy = read(1, 0);
    assert_eq!(healthy["faults"]["state"], "whole", "{}", healthy["faults"]);
    // As many in all, but not of the same units.
    let stored = &read(0, 1)["faults"]["data"]["stored"];
    for both in ["1 and 0 codes; control unit 7E9", "0 and 1 codes"] {
        assert!(says(&stored["reason"], both), "{stored}");
    }
}

/// It did not offer to say it, so it is no measurement, but nobody can call its empty list whole.
#[test]
fn a_count_that_a_unit_did_not_offer_can_contradict_its_list() {
    let both = |engine: &str, gearbox: &str| format!("{engine}\r{gearbox}");
    let none = |service: &str| {
        let of = |unit: &str| format!("{unit} 02 {service} 00 00 00 00 00 00");
        both(&of("7E8"), &of("7E9"))
    };
    let offers = "7E8 06 41 00 80 00 00 00 00\r7E9 06 41 00 00 10 00 00 00";
    let read = |gearbox: u8| {
        full(&[
            ("0100", offers),
            ("03", &none("43")),
            ("07", &none("47")),
            ("0A", &none("4A")),
            ("0101", &both(&light("7E8", 0), &light("7E9", gearbox))),
        ])
    };
    let found = read(1);
    let stored = &found["faults"]["data"]["stored"];
    assert_eq!(stored["ok"], false, "{stored}");
    assert!(says(&stored["reason"], "7E9"), "{stored}");
    assert!(says(&stored["reason"], "0 and 1 codes"), "{stored}");
    for full in [&found, &read(0)] {
        let replies = full["warning_light"]["data"].as_array().unwrap();
        assert_eq!(replies.len(), 1, "only 7E8 offered it");
    }
    assert_eq!(read(0)["faults"]["state"], "whole");
}

/// That it says so twice makes it no less true. What it says is no measurement that could be taken back.
#[test]
fn a_count_that_a_unit_did_not_offer_counts_also_when_it_comes_again() {
    let both = |service: &str| {
        let of = |unit: &str| format!("{unit} 02 {service} 00 00 00 00 00 00");
        format!("{}\r{}", of("7E8"), of("7E9"))
    };
    let counts = format!("{}\r{}", light("7E8", 0), light("7E9", 1));
    let car = clean_with(&[
        (
            "0100",
            "7E8 06 41 00 80 00 00 00 00\r7E9 06 41 00 00 10 00 00 00",
        ),
        ("03", &both("43")),
        ("07", &both("47")),
        ("0A", &both("4A")),
        ("0101", &counts),
    ]);
    let again = end(&light("7E9", 1));
    let found = full_with(vec![car.behind("0600", 1, 100, &again)], &[]);
    let stored = &found["faults"]["data"]["stored"];
    assert_eq!(stored["ok"], false, "{found}");
    assert!(says(&stored["reason"], "0 and 1 codes"), "{stored}");
}

#[test]
fn lists_that_name_a_code_not_equally_often_are_not_the_same() {
    let (one, two) = (end(P0171), end("7E8 06 43 02 01 71 01 71 00"));
    for (lists, counted) in [
        ([&two, &one, &one], 1),
        ([&one, &two, &one], 1),
        ([&one, &one, &two], 1),
        ([&two, &one, &two], 2),
        ([&two, &two, &one], 2),
    ] {
        let read = |count_of_unit| {
            let car = clean_with(&[("0101", &light("7E8", count_of_unit))]);
            let cars = lists.iter().zip(1..);
            let car = cars.fold(car, |car, (list, nth)| car.answer("03", nth, list));
            let sent = car.sent();
            let stored = full_with(vec![car], &[])["faults"]["data"]["stored"].clone();
            assert_eq!(stored["codes"], json!(["P0171"]), "{stored}");
            (stored["ok"].clone(), count(&sent, "03"))
        };
        let readings = if lists[0] == lists[1] { 2 } else { 3 };
        assert_eq!(read(counted), (json!(true), readings), "{lists:?}");
        assert_eq!(read(3 - counted).0, false, "{lists:?}");
    }
}

#[test]
fn without_a_count_or_a_certain_list_nothing_changes() {
    for silent in ["NO DATA", "7E8 03 7F 01 12 00 00 00 00"] {
        let full = full(&[("0101", silent)]);
        assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
    }
    // The list has a reason of its own already.
    let read = |counted| {
        let car = clean_with(&[("0101", &light("7E8", counted))]).answer("03", 2, &end(P0171));
        full_with(vec![car.answer("03", 3, &end("NO DATA"))], &[])["faults"].clone()
    };
    assert_eq!(read(0)["state"], "incomplete");
    assert_eq!(read(1), read(0));
}

/// Also in what is left of a reading that is broken off, and only as long as the count itself is believed.
#[test]
fn the_count_is_compared_at_every_step() {
    let mut steps = Vec::new();
    let mut keep = |full: &FullRead| {
        let full = value(full);
        steps.push((
            full["warning_light"]["state"].clone(),
            full["faults"]["state"].clone(),
        ));
        Ok(())
    };
    let car = clean_with(&[("0101", &light("7E8", 1))]);
    let car = car.behind("0900", 1, 100, &end(&light("7E8", 0)));
    let mut open = one_by_one(vec![car, clean_with(&[])]);
    read::full_read(&psa(), &[], &mut open, &mut keep).unwrap();
    let light = steps
        .iter()
        .position(|(light, _)| light == "whole")
        .unwrap();
    assert_eq!(steps[light - 1].1, "whole");
    assert_eq!(steps[light].1, "incomplete");
    // It came once more and said something else, so nobody knows the count.
    let last = steps.last().unwrap();
    assert_eq!(last, &(json!("incomplete"), json!("whole")));
}

// ---- whose car it is -------------------------------------------------------------------------------

const NUMBER: (&str, &str) = ("0900", "7E8 06 49 00 40 00 00 00 00");

#[test]
fn only_a_vehicle_number_says_whose_car_it_is() {
    let read = |data: &[u8]| {
        let answer = message("7E8", &[&[0x49, 0x02], data].concat());
        full(&[NUMBER, ("0902", &answer)])["vehicle"].clone()
    };
    for good in [
        b"TEST0000000000001",
        b"ABCDEFGHJKLMNPRST",
        b"UVWXYZ12345678900",
    ] {
        let vehicle = read(&[&[1][..], good].concat());
        assert_eq!(vehicle["state"], "whole", "{vehicle}");
        let text = std::str::from_utf8(good).unwrap();
        assert_eq!(vehicle["data"][0]["meaning"]["items"], json!([text]));
    }
    let with = |number: &[u8; 17]| [&[1][..], number].concat();
    let bad = [
        vec![0],
        with(&[0; 17]),
        with(&[0xFF; 17]),
        with(b"TEST000000000000\0"),
        with(b"TEST0000 00000001"),
        with(b"TEST000000000000I"),
        with(b"TEST000000000000O"),
        with(b"TEST000000000000Q"),
        with(b"test0000000000001"),
        [&[2][..], b"TEST0000000000001TEST0000000000002"].concat(),
        // One byte is missing.
        [&[1][..], b"TEST000000000000"].concat(),
    ];
    for data in bad {
        let vehicle = read(&data);
        assert_eq!(vehicle["state"], "incomplete", "{vehicle}");
        let number = &vehicle["data"][0];
        assert_eq!(number["raw"], argamak::common::hex(&data), "{number}");
        assert!(number["meaning"].is_null(), "{number}");
        assert!(says(&number["reason"], "whose car this is"), "{number}");
    }
}

#[test]
fn units_that_give_different_vehicle_numbers_leave_the_car_unknown() {
    let number = |unit: &str, last: char| {
        let text = format!("TEST000000000000{last}");
        message(unit, &[&[0x49, 0x02, 1], text.as_bytes()].concat())
    };
    let offers = "7E8 06 49 00 40 00 00 00 00\r7E9 06 49 00 40 00 00 00 00";
    let one_offers = "7E8 06 49 00 40 00 00 00 00\r7E9 06 49 00 00 00 00 00 00";
    let read = |offers: &str, last: char| {
        let both = format!("{}\r{}", number("7E8", '1'), number("7E9", last));
        full(&[("0900", offers), ("0902", &both)])["vehicle"].clone()
    };
    // Also when one of them had not said that it knows a number.
    let found = read(one_offers, '2');
    assert_eq!(found["state"], "incomplete", "{found}");
    assert!(found["data"][0]["meaning"].is_null(), "{found}");
    assert_eq!(read(one_offers, '1')["state"], "whole");

    let found = read(offers, '2');
    assert_eq!(found["state"], "incomplete", "{found}");
    assert!(
        says(&found["reason"], "different vehicle numbers"),
        "{found}"
    );
    for (at, last) in [(0, "31"), (1, "32")] {
        let one = &found["data"][at];
        assert!(one["raw"].as_str().unwrap().ends_with(last), "{one}");
        assert!(one["meaning"].is_null(), "{one}");
        assert!(says(&one["reason"], "whose car this is"), "{one}");
    }
    let same = read(offers, '1');
    assert_eq!(same["state"], "whole", "{same}");
    assert_eq!(
        same["data"][1]["meaning"]["items"],
        json!(["TEST0000000000001"])
    );
}

// ---- who is missing after a new connection -------------------------------------------------------

/// Both units offer 21, and the connection breaks before it is asked for.
fn two_units(sent: &Times) -> Late {
    let car = clean_with(&[
        (
            "0100",
            "7E8 06 41 00 00 10 00 01 00\r7E9 06 41 00 00 10 00 01 00",
        ),
        (
            "0120",
            "7E8 06 41 20 80 00 00 00 00\r7E9 06 41 20 80 00 00 00 00",
        ),
        (
            "0121",
            "7E8 04 41 21 00 01 00 00 00\r7E9 04 41 21 00 64 00 00 00",
        ),
    ]);
    car.log_into(sent).answer("010C", 1, &end("STOPPED"))
}

#[test]
fn a_unit_that_offered_a_value_is_missed_on_the_next_connection_too() {
    // The end of one line and the beginning of the next are lost, and then the car is silent.
    let joined = end("7E8 04 41 21 00 64 00 00 00");
    let sent = Times::default();
    let car = || {
        let car = two_units(&sent).answer("0121", 1, &joined);
        car.answer("0121", 2, &end("NO DATA"))
    };
    let found = full_with(vec![car(), car()], &[]);
    let distance = one(&found, "live", "7E8", "21");
    assert!(distance["raw"].is_null(), "{distance}");
    assert!(says(&distance["reason"], "7E9"), "{distance}");

    // It is not heard at all any more.
    let sent = Times::default();
    let alone = || {
        let car = two_units(&sent);
        // Twice for the adapter, twice for the lists, three times for the values, and then on the new
        // connection.
        let car = car.answer("0100", 8, &end("7E8 06 41 00 00 10 00 01 00"));
        let car = car.answer("0100", 9, &end("7E8 06 41 00 00 10 00 01 00"));
        (1..=4).fold(car, |car, nth| car.answer("0121", nth, &joined))
    };
    let found = full_with(vec![alone(), alone()], &[]);
    let distance = one(&found, "live", "7E8", "21");
    assert!(says(&distance["reason"], "7E9"), "{distance}");
    assert_eq!(count(&sent, "0121"), 4, "one question has one limit");
}

#[test]
fn a_new_connection_takes_nothing_from_units_that_answer() {
    let sent = Times::default();
    let found = full_with(vec![two_units(&sent), two_units(&sent)], &[]);
    assert_eq!(one(&found, "live", "7E8", "21")["raw"], "00 01");
    assert_eq!(one(&found, "live", "7E9", "21")["raw"], "00 64");
    assert_eq!(count(&sent, "0121"), 1);
    // Without the engine unit the others keep their values.
    let sent = Times::default();
    let car = || {
        let gearbox = end("7E9 04 41 21 00 64 00 00 00");
        (1..=4).fold(two_units(&sent), |car, nth| {
            car.answer("0121", nth, &gearbox)
        })
    };
    let found = full_with(vec![car(), car()], &[]);
    assert_eq!(one(&found, "live", "7E9", "21")["raw"], "00 64");
    assert!(one(&found, "live", "7E8", "21")["raw"].is_null());
}

/// Both offer what is kept with a code, and only the engine unit keeps something. The other one may fill its
/// answer with zeros all the same: when the end of one line and the beginning of the next get lost, these
/// zeros stand behind the name of the engine unit.
#[test]
fn a_value_of_a_frame_is_not_believed_while_a_unit_is_missing() {
    let offers = "7E8 07 42 00 00 50 10 00 00\r7E9 07 42 00 00 50 10 00 00";
    let read = |speed: &str| {
        let found = full(&[
            ("020000", offers),
            (
                "020200",
                "7E8 05 42 02 00 01 71 00 00\r7E9 05 42 02 00 00 00 00 00",
            ),
            ("020400", "7E8 04 42 04 00 66 00 00 00"),
            ("020C00", speed),
        ]);
        one(&found, "freeze_frame", "7E8", "0C").clone()
    };
    let engine = "7E8 05 42 0C 00 1A F8 00 00";
    let both = read(&format!("{engine}\r7E9 05 42 0C 00 00 00 00 00"));
    assert_eq!(both["meaning"]["value"], 1726.0, "{both}");
    let joined = read("7E8 05 42 0C 00 00 00 00 00");
    assert!(joined["raw"].is_null(), "{joined}");
    assert!(says(&joined["reason"], "7E9"), "{joined}");
}

// ---- lists of what there is ------------------------------------------------------------------------

/// The frame is whole, and what it says it holds is no such list: it has four bytes.
#[test]
fn a_list_of_what_there_is_with_another_length_is_asked_for_again() {
    let of_car: [(&str, &[u8], &str); 5] = [
        ("0100", &[0x41, 0x00], "live"),
        ("0120", &[0x41, 0x20], "live"),
        ("020000", &[0x42, 0x00, 0x00], "freeze_frame"),
        ("0600", &[0x46, 0x00], "test_results"),
        ("0900", &[0x49, 0x00], "vehicle"),
    ];
    let healthy = clean_with(&[]);
    let sent = healthy.sent();
    let healthy = full_with(vec![healthy], &[]);
    for (request, start, part) in of_car {
        let lengths = [&[][..], &[0x40], &[0x40, 0, 0], &[0x40, 0, 0, 0, 1]];
        for (data, wrong_times) in lengths.into_iter().flat_map(|data| [(data, 1), (data, 2)]) {
            let wrong = end(&message("7E8", &[start, data].concat()));
            let car = clean_with(&[]);
            let car = (1..=wrong_times).fold(car, |car, nth| car.answer(request, nth, &wrong));
            let again = car.sent();
            let found = full_with(vec![car], &[]);
            let what = format!("{request} {data:02X?} {wrong_times}");
            assert_eq!(found[part]["state"], "whole", "{what}: {}", found[part]);
            let ids = |full: &Value| full[part]["data"].as_array().unwrap().len();
            assert_eq!(ids(&found), ids(&healthy), "{what}");
            assert!(
                count(&again, request) <= count(&sent, request) + 2,
                "{what}"
            );
            // One such answer costs no connection.
            if wrong_times == 1 {
                assert_eq!(count(&again, "ATZ"), count(&sent, "ATZ"), "{what}");
            }
        }
    }
    // Filler behind the four is no part of it.
    let filled = clean_with(&[("0900", "7E8 07 49 00 54 40 00 00 AA")]);
    let again = filled.sent();
    assert_eq!(full_with(vec![filled], &[])["vehicle"]["state"], "whole");
    assert_eq!(count(&again, "0900"), count(&sent, "0900"));
    // A unit that has no other gets no more than the limit of one question.
    let car = clean_with(&[("0900", "7E8 03 49 00 40 00 00 00 00")]);
    let sent = car.sent();
    let found = full_with(vec![car], &[]);
    assert_eq!(count(&sent, "0900"), 4);
    assert_eq!(count(&sent, "0902"), 0);
    assert_eq!(
        found["vehicle"]["state"], "not read",
        "{}",
        found["vehicle"]
    );
}

// ---- connections that fail -------------------------------------------------------------------------

/// Connections that share one list of what was sent, so that the nth time is counted over all of them.
fn connections(car: impl Fn(Late) -> Late) -> (Vec<Late>, Times) {
    let sent = Times::default();
    let cars = (0..9).map(|_| car(clean_with(&[(LIST, "68D 03 59 02 FF 00 00 00 00")])));
    (cars.map(|car| car.log_into(&sent)).collect(), sent)
}

#[test]
fn two_failed_connections_in_a_row_end_all_standard_parts() {
    let silent = end("NO DATA");
    // The first two are those of the adapter.
    let (cars, sent) = connections(|car| car.answer("0100", 3, &silent).answer("0100", 4, &silent));
    let found = full_with(cars, &["abs"]);
    assert_eq!(count(&sent, "0100"), 4);
    assert_eq!(found["faults"]["state"], "not read");
    for part in [
        "warning_light",
        "live",
        "freeze_frame",
        "vehicle",
        "test_results",
    ] {
        let reason = &found[part]["reason"];
        assert!(
            says(reason, "could not be connected to again") && says(reason, "NO DATA"),
            "{part}: {reason}"
        );
    }
    // A module is asked all the same.
    assert_eq!(found["modules"][0]["faults"]["state"], "whole");

    // One for the lists of codes, which are then left, and one for the rest.
    let one_each = |car: Late| {
        let car = car
            .answer("0100", 3, &silent)
            .answer("0A", 1, &end("STOPPED"));
        car.answer("0100", 6, &silent).answer("0100", 7, &silent)
    };
    let (cars, sent) = connections(one_each);
    let found = full_with(cars, &[]);
    assert_eq!(count(&sent, "0100"), 7);
    assert!(says(
        &found["vehicle"]["reason"],
        "could not be connected to again"
    ));
}

#[test]
fn a_connection_that_works_sets_the_failed_ones_back() {
    let silent = end("NO DATA");
    let (cars, _) = connections(|car| car.answer("0100", 3, &silent));
    let found = full_with(cars, &[]);
    for part in ["faults", "live", "vehicle", "test_results"] {
        assert_eq!(found[part]["state"], "whole", "{part}: {}", found[part]);
    }
    // Two that failed, with one that worked in between.
    let apart = |car: Late| {
        let car = car
            .answer("0100", 3, &silent)
            .answer("0A", 1, &end("STOPPED"));
        car.answer("0100", 6, &silent)
    };
    let (cars, _) = connections(apart);
    let found = full_with(cars, &[]);
    for part in ["live", "vehicle", "test_results"] {
        assert_eq!(found[part]["state"], "whole", "{part}: {}", found[part]);
    }
}

// ---- test results ------------------------------------------------------------------------------

/// The one test of monitor 01 with this scaling: its value and its limits.
fn test_result(scaling: u8, numbers: [u16; 3]) -> Value {
    let numbers = numbers.into_iter().flat_map(u16::to_be_bytes);
    let record: Vec<u8> = [0x46, 0x01, 0x81, scaling]
        .into_iter()
        .chain(numbers)
        .collect();
    let full = full(&[
        ("0600", "7E8 06 46 00 80 00 00 00 00"),
        ("0601", &message("7E8", &record)),
    ]);
    // The bytes came whole, whatever they mean.
    assert_eq!(full["test_results"]["state"], "whole");
    one(&full, "test_results", "7E8", "01")["meaning"]["tests"][0].clone()
}

#[test]
fn a_test_without_a_known_scaling_or_with_limits_the_wrong_way_round_has_no_verdict() {
    for scaling in [0x00, 0xFF] {
        let found = test_result(scaling, [5, 1, 10]);
        assert!(found["passed"].is_null(), "{found}");
        assert!(says(&found["reason"], "scaling"), "{found}");
        assert_eq!(found["value"], 5, "the numbers stay: {found}");
    }
    // Also when they are the wrong way round only with their sign.
    for (scaling, numbers) in [(0x0A, [5, 10, 1]), (0x8A, [5, 1, 0xFFFE])] {
        let found = test_result(scaling, numbers);
        assert!(found["passed"].is_null(), "{found}");
        assert!(says(&found["reason"], "above"), "{found}");
    }
}

#[test]
fn a_test_with_limits_in_order_has_its_verdict() {
    for (scaling, numbers, passed) in [
        (0x0A, [5, 1, 10], true),
        (0x0A, [11, 1, 10], false),
        (0x0A, [5, 5, 5], true),
        (0x01, [5, 0, 0xFFFF], true),
        (0x8A, [0xFFFF, 0xFFFE, 1], true),
        (0xFE, [0xFFFD, 0xFFFE, 1], false),
    ] {
        let found = test_result(scaling, numbers);
        assert_eq!(found["passed"], passed, "{found}");
        assert!(found["reason"].is_null(), "{found}");
    }
    let idle = test_result(0x0A, [0, 0, 0]);
    assert!(
        idle["passed"].is_null() && says(&idle["reason"], "not run"),
        "{idle}"
    );
}

// ---- codes of a module --------------------------------------------------------------------------

/// The list of the airbag with these codes, each with its state.
fn airbag(codes: &[[u8; 4]]) -> Value {
    let list = message("644", &[&[0x59, 0x02, 0xFF], &codes.concat()[..]].concat());
    let car = clean_with(&[(LIST, &list)]);
    value(&read::module_faults(&psa(), Box::new(car), "airbag").unwrap())
}

#[test]
fn a_code_with_two_states_in_one_answer_is_not_certain() {
    const CODE: [u8; 3] = [0x90, 0x03, 0x55];
    let with = |state: u8| [CODE[0], CODE[1], CODE[2], state];
    let states = |found: &Value| -> Vec<String> {
        let codes = found["codes"].as_array().unwrap().iter();
        codes
            .map(|code| code["status"].as_str().unwrap().to_owned())
            .collect()
    };
    let found = airbag(&[with(0x01), with(0x08)]);
    assert_eq!(found["ok"], false, "{found}");
    assert_eq!(states(&found), ["01", "08"], "{found}");
    assert!(says(&found["reason"], "more than one state"), "{found}");
    assert_eq!(found["notes"], json!([]), "nothing is left out: {found}");
    // Also when one of the two is no state that is shown otherwise.
    let found = airbag(&[with(0x01), with(0x40)]);
    assert_eq!(
        (&found["ok"], states(&found)),
        (&json!(false), vec!["01".into(), "40".into()])
    );

    // The same twice is said once, and another failure of the same part is another code.
    let found = airbag(&[with(0x09), with(0x09)]);
    assert_eq!(
        (&found["ok"], states(&found)),
        (&json!(true), vec!["09".into()])
    );
    let found = airbag(&[with(0x01), [0x90, 0x03, 0x56, 0x08]]);
    assert_eq!(found["ok"], true, "{found}");
}

#[test]
fn both_states_of_one_answer_stay_whatever_comes_after_it() {
    let list = |states: &[u8]| {
        let codes = states.iter().flat_map(|state| [0x90, 0x03, 0x55, *state]);
        let codes: Vec<u8> = [0x59, 0x02, 0xFF].into_iter().chain(codes).collect();
        message("652", &codes)
    };
    let read = |first: &[u8]| {
        let car = clean_with(&[(LIST, &list(&[0x01]))]).answer(LIST, 1, &end(&list(first)));
        value(&read::module_faults(&psa(), Box::new(car), "bsi").unwrap())
    };
    for other in [0x08, 0x40] {
        let found = read(&[0x01, other]);
        assert_eq!(found["ok"], false, "{found}");
        assert_eq!(found["codes"][0]["status"], "01", "{found}");
        assert_eq!(
            found["seen_once"][0]["status"],
            format!("{other:02X}"),
            "{found}"
        );
        assert!(says(&found["reason"], "more than one state"), "{found}");
        assert!(!says(&found["reason"], "has all codes"), "{found}");
    }
    // A state that only changed between two answers is that of the two that agree, as before.
    let found = read(&[0x08]);
    assert_eq!(
        (&found["ok"], &found["seen_once"]),
        (&json!(true), &json!([]))
    );
}

#[test]
fn the_bytes_of_a_module_code_stand_beside_its_name() {
    let found = airbag(&[[0x92, 0x34, 0x11, 0x09]]);
    let code = &found["codes"][0];
    assert_eq!(
        (&code["code"], &code["raw"]),
        (&json!("B1234-11"), &json!("92 34 11"))
    );
    // How a unit writes its codes is its own affair, and nothing is wrong with that.
    assert_eq!(
        (&found["ok"], &found["reason"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(found["notes"], airbag(&[])["notes"]);
}

// ---- names and texts -----------------------------------------------------------------------------

#[test]
fn a_calibration_loses_only_what_fills_it_up() {
    let read = |text: &[u8; 16]| {
        let answer = message("7E8", &[&[0x49, 0x04, 0x01], &text[..]].concat());
        let list = ("0900", "7E8 06 49 00 10 00 00 00 00");
        let vehicle = full(&[list, ("0904", &answer)])["vehicle"].clone();
        assert_eq!(vehicle["state"], "whole", "{vehicle}");
        vehicle["data"][0]["meaning"]["items"][0].clone()
    };
    assert_eq!(read(b"A  B\0\0\0\0\0\0\0\0\0\0\0\0"), "A  B");
    assert_eq!(read(b"A B\0\0\0\0\0\0\0\0\0\0\0\0\0"), "A B");
    assert_eq!(read(b" A \0\0\0\0\0\0\0\0\0\0\0\0\0"), " A ");
    assert_eq!(read(b"SIMCALIBRATION01"), "SIMCALIBRATION01");
}

// ---- when a part is given up ----------------------------------------------------------------------

/// A car that offers 01, 04, 05, 06, 07 and 0C, and is silent for these.
fn silent_for(ids: &[&str]) -> (Value, Times) {
    let requests: Vec<String> = ids.iter().map(|id| format!("01{id}")).collect();
    let silent = requests.iter().map(|request| (&request[..], "NO DATA"));
    let mut answers = vec![
        ("0100", "7E8 06 41 00 9E 10 00 00 00"),
        ("010C", "7E8 04 41 0C 1A F8 00 00 00"),
    ];
    answers.extend(silent);
    let car = clean_with(&answers);
    let sent = car.sent();
    (full_with(vec![car], &[]), sent)
}

#[test]
fn silence_counts_for_the_part_in_which_it_was() {
    let (found, sent) = silent_for(&["01", "04", "05", "06", "07"]);
    assert_eq!(one(&found, "live", "7E8", "0C")["meaning"]["value"], 1726.0);
    // Three times is the list asked for, and not once more for the second part.
    assert_eq!(count(&sent, "0100"), count(&silent_for(&[]).1, "0100"));
    // Five in the part itself are enough to leave the rest of it.
    let sent = Times::default();
    let ids = ["04", "05", "06", "07", "0B", "0C", "0D"];
    let requests = ids.map(|id| format!("01{id}"));
    let silent: Vec<(&str, &str)> = requests.iter().map(|one| (&one[..], "NO DATA")).collect();
    let found = full_with(vec![clean_with(&silent).log_into(&sent)], &[]);
    assert_eq!(count(&sent, "010C"), 0);
    assert!(says(
        &one(&found, "live", "7E8", "0C")["reason"],
        "not tried"
    ));
}
