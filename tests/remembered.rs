//! What a command has heard belongs to the command, whatever connection it came on and whatever was being
//! asked: which control units there are, and every code or value that came out of turn.

mod common;

use argamak::car::Config;
use argamak::common::Source;
use argamak::link::{Line, Transport};
use argamak::read::{self, About, FullRead};
use common::late::{Late, Times, count, when};
use common::{car, psa, scratch};
use serde::Serialize;
use serde_json::{Value, json};
use std::io;
use std::time::Duration;

const ENGINE: &str = "7E8 06 41 00 9E 3E 80 01 00";
const BOTH: &str = "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 00 00";
const NONE: &str = "7E8 02 43 00 00 00 00 00 00";
const P0171: &str = "7E8 04 43 01 01 71 00 00 00";
const NONE_PENDING: &str = "7E8 02 47 00 00 00 00 00 00";
const NONE_PERMANENT: &str = "7E8 02 4A 00 00 00 00 00 00";
const LIST: &str = "190209";
const LISTS: [&str; 3] = ["stored", "pending", "permanent"];

fn end(text: &str) -> String {
    format!("{text}\r\r>")
}

fn value(found: &impl Serialize) -> Value {
    serde_json::to_value(found).unwrap()
}

/// A car without any code that also gives these answers.
fn clean_with(answers: &[(&str, &str)]) -> Late {
    let none = [
        ("03", NONE),
        ("07", NONE_PENDING),
        ("0A", NONE_PERMANENT),
        // A car without a code keeps no frame.
        ("020200", "7E8 05 42 02 00 00 00 00 00"),
    ];
    Late::new(car(&[&none[..], answers].concat()))
}

fn clean() -> Late {
    clean_with(&[])
}

/// Gives one connection after the other, and then no more.
fn one_by_one(cars: Vec<Late>) -> impl FnMut() -> Result<Box<dyn Transport>, String> {
    let mut cars = cars.into_iter();
    move || match cars.next() {
        Some(car) => Ok(Box::new(car)),
        None => Err("the adapter is gone".into()),
    }
}

fn full(cars: Vec<Late>) -> Value {
    full_with(cars, &[])
}

fn full_with(cars: Vec<Late>, modules: &[&str]) -> Value {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    let mut open = one_by_one(cars);
    value(&read::full_read(&psa(), &modules, &mut open, &mut |_| Ok(())).unwrap())
}

/// What is in the file at the first step at which `reached` is true. The reading is broken off there.
fn broken_off(cars: Vec<Late>, reached: fn(&Value) -> bool) -> Value {
    let mut file = Value::Null;
    let mut keep = |full: &FullRead| {
        file = value(full);
        match reached(&file) {
            true => Err("broken off".to_owned()),
            false => Ok(()),
        }
    };
    let ended = read::full_read(&psa(), &[], &mut one_by_one(cars), &mut keep);
    assert_eq!(ended.err().as_deref(), Some("broken off"));
    file
}

fn report(cars: Vec<Late>, modules: &[&str]) -> Value {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    let mut open = one_by_one(cars);
    value(&read::test_report(&psa(), About::default(), &modules, &mut open).unwrap())
}

fn check<'a>(report: &'a Value, what: &str) -> &'a Value {
    let mut checks = report["checks"].as_array().unwrap().iter();
    checks.find(|check| check["what"] == what).unwrap()
}

fn says(value: &Value, part: &str) -> bool {
    value.as_str().is_some_and(|text| text.contains(part))
}

/// The stored codes are not known, and the code that came out of turn is shown.
fn assert_p0171_seen(full: &Value) {
    let stored = &full["faults"]["data"]["stored"];
    assert_eq!(stored["ok"], false, "{stored}");
    assert_eq!(stored["seen_once"], json!(["P0171"]), "{stored}");
    assert_eq!(full["faults"]["state"], "incomplete", "{}", full["faults"]);
}

#[test]
fn a_car_that_says_nothing_out_of_turn_has_whole_lists() {
    let full = full(vec![clean()]);
    assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
    let report = report(vec![clean()], &[]);
    assert_eq!(check(&report, "stored fault codes")["answered"], true);
}

// ---- which units there are ----------------------------------------------------------------------

/// Two units answer the first question of the command, and later the gearbox is not heard any more.
fn gearbox_goes_silent() -> Late {
    let two = end(BOTH);
    clean_with(&[("0100", ENGINE)])
        .answer("0100", 1, &two)
        .answer("0100", 2, &two)
}

#[test]
fn a_unit_that_was_there_at_the_start_is_missed_in_every_list() {
    let full = full(vec![gearbox_goes_silent()]);
    assert_eq!(
        full["adapter"]["data"]["control_units"],
        json!(["7E8", "7E9"])
    );
    for list in LISTS {
        let list = &full["faults"]["data"][list];
        assert!(
            list["ok"] == false && says(&list["reason"], "7E9"),
            "{list}"
        );
    }
    // It has answered this very question before.
    assert_eq!(full["live"]["state"], "incomplete");
    assert!(says(&full["live"]["reason"], "7E9"), "{}", full["live"]);

    let report = report(vec![gearbox_goes_silent()], &[]);
    for list in LISTS {
        let list = check(&report, &format!("{list} fault codes"));
        assert!(
            list["answered"] == false && says(&list["detail"], "7E9"),
            "{list}"
        );
    }
}

// ---- codes that come out of turn -----------------------------------------------------------------

/// Status is done, and the connection breaks in the middle of the first round of lists.
fn breaks_in_the_first_round() -> Late {
    clean().answer("0A", 1, &end("STOPPED"))
}

#[test]
fn a_connection_that_fails_at_its_start_has_been_heard_too() {
    // As the answer to the first question, and beside the answer to a setting.
    let settled = format!("OK\r{P0171}");
    for (command, said) in [("0100", P0171), ("ATH1", &settled)] {
        let second = clean().answer(command, 1, &end(said));
        let full = full(vec![breaks_in_the_first_round(), second, clean()]);
        assert_p0171_seen(&full);
    }
}

#[test]
fn a_code_is_shown_also_when_no_list_was_ever_read() {
    let first = clean().answer("0100", 3, &end(P0171));
    let full = full(vec![first]);
    assert_p0171_seen(&full);
    let stored = &full["faults"]["data"]["stored"];
    assert!(says(&stored["reason"], "not sent"), "{stored}");
    assert_eq!(stored["readings"], 0, "{stored}");
    let pending = &full["faults"]["data"]["pending"];
    assert!(
        pending["ok"] == false && pending["codes"].is_null(),
        "{pending}"
    );
}

#[test]
fn a_code_that_comes_in_a_later_part_reaches_the_list_of_codes() {
    let empty = ("0600", "7E8 06 46 00 00 00 00 00 00");
    let last = clean_with(&[empty]).behind("0600", 1, 100, &end(P0171));
    assert_p0171_seen(&full(vec![last, clean()]));
    let middle = clean().answer("020000", 1, &end(P0171));
    assert_p0171_seen(&full(vec![middle, clean()]));
    // The report reads live values behind the lists.
    let live = clean().answer("010C", 1, &end(P0171));
    let report = report(vec![live, clean()], &[]);
    let stored = check(&report, "stored fault codes");
    assert!(
        stored["answered"] == false && says(&stored["detail"], "1 code was"),
        "{stored}"
    );
}

#[test]
fn a_unit_that_is_first_heard_in_a_later_part_is_missed_in_the_lists() {
    let both = "7E8 06 49 00 54 40 00 00 00\r7E9 06 49 00 54 40 00 00 00";
    let full = full(vec![clean_with(&[("0900", both)])]);
    let stored = &full["faults"]["data"]["stored"];
    assert!(
        stored["ok"] == false && says(&stored["reason"], "7E9"),
        "{stored}"
    );
}

#[test]
fn a_code_that_comes_after_silence_is_not_lost() {
    for (module, silent) in [("airbag", "644"), ("bsi", "652")] {
        let late = end(&format!("{silent} 07 59 02 FF 90 03 55 08"));
        let car = Late::new(car(&[(LIST, "NO DATA")])).behind(LIST, 1, 100, &late);
        let sent = car.sent();
        let found = read::module_faults(&psa(), Box::new(car), module);
        let found = value(&found.unwrap_or_else(|e| panic!("{module}: {e}")));
        assert_eq!(found["ok"], false, "{found}");
        assert!(found["codes"].is_null(), "{found}");
        assert_eq!(found["seen_once"][0]["code"], "B1003-55", "{found}");
        assert!(says(&found["reason"], "NO DATA"), "{found}");
        assert_eq!(count(&sent, LIST), 1);
    }
    // A module that really said nothing is an error as before.
    let silent = car(&[(LIST, "NO DATA")]);
    let error = read::module_faults(&psa(), silent, "airbag").err().unwrap();
    assert!(error.contains("did not answer"), "{error}");
}

/// STOPPED ends the connection, and the code is still on its way or in the same packet.
#[test]
fn a_connection_is_heard_out_before_it_goes() {
    let together = clean().answer("020000", 1, &format!("STOPPED\r\r>{}", end(P0171)));
    assert_p0171_seen(&full(vec![together, clean()]));
    let behind = clean()
        .answer("020000", 1, &end("STOPPED"))
        .behind("020000", 1, 900, &end(P0171));
    assert_p0171_seen(&full(vec![behind, clean()]));
}

/// Is gone when it is looked whether something more came, after a command was answered for the nth time.
struct Gone(Late, &'static str, usize);

impl Transport for Gone {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        if timeout.is_zero() && count(&self.0.sent(), self.1) == self.2 {
            return Err(io::Error::other("connection reset"));
        }
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        self.0.source()
    }
}

#[test]
fn what_came_before_the_link_broke_is_not_lost() {
    let both = format!("{}{}", end(NONE), end(P0171));
    let link = Gone(clean().answer("03", 2, &both), "03", 2);
    let found = value(&read::faults(&psa(), Box::new(link)).unwrap());
    let stored = &found["stored"];
    assert_eq!(stored["seen_once"], json!(["P0171"]), "{stored}");
    assert_eq!(stored["ok"], false, "{stored}");
}

#[test]
fn a_request_that_never_went_out_is_no_reading() {
    let link = Gone(clean_with(&[(LIST, AIRBAG_CODE)]), LIST, 1);
    let sent = link.0.sent();
    let found = value(&read::module_faults(&psa(), Box::new(link), "airbag").unwrap());
    assert_eq!(count(&sent, LIST), 1);
    assert_eq!(found["readings"], 1, "{found}");
    assert!(says(&found["reason"], "connection reset"), "{found}");
}

/// The third reset is that of the conversation after the lists.
#[test]
fn a_code_around_a_reset_is_not_lost() {
    let before_the_name = clean().answer("ATZ", 3, &end(&format!("{P0171}\rELM327 v1.5")));
    assert_p0171_seen(&full(vec![before_the_name]));
    let between_two = clean()
        .answer("ATZ", 3, &end("?"))
        .behind("ATZ", 3, 100, &end(P0171));
    let sent = between_two.sent();
    assert_p0171_seen(&full(vec![between_two]));
    assert_eq!(count(&sent, "ATZ"), 4);
}

#[test]
fn what_an_adapter_prints_while_it_starts_is_no_code() {
    let noisy = clean().answer("ATZ", 3, &end("#\u{fffd}! M327 v1.5"));
    let sent = noisy.sent();
    let full = full(vec![noisy]);
    assert_eq!(count(&sent, "ATZ"), 4);
    assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
}

#[test]
fn a_list_whose_setting_failed_was_not_read() {
    for setting in ["ATAT0", "ATSTFF"] {
        let car = clean().answer(setting, 1, &format!("STOPPED\r\r>{}", end(P0171)));
        let sent = car.sent();
        let found = value(&read::faults(&psa(), Box::new(car)).unwrap());
        let stored = &found["stored"];
        assert_eq!(count(&sent, "03"), 0);
        assert_eq!(stored["seen_once"], json!(["P0171"]), "{stored}");
        assert_eq!(stored["readings"], 0, "{stored}");
    }
}

// ---- modules, which have a conversation of their own ---------------------------------------------

const AIRBAG_NONE: &str = "644 03 59 02 FF 00 00 00 00";
const ABS_NONE: &str = "68D 03 59 02 FF 00 00 00 00";
const AIRBAG_CODE: &str = "644 07 59 02 FF 90 03 55 08";
const BODY_NONE: &str = "652 03 59 02 FF 00 00 00 00";
const BODY_CODE: &str = "652 07 59 02 FF 90 03 55 08";

/// Also when something of what it says is damaged. In some cars a module has an address of standard OBD, and
/// need not answer the whole car all the same.
#[test]
fn a_module_is_no_unit_that_the_lists_of_the_car_wait_for() {
    let damaged = clean_with(&[(LIST, BODY_NONE)]).answer(LIST, 1, &end("652 03 59 02"));
    let full = full_with(vec![damaged], &["bsi"]);
    assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
    let body = &full["modules"][0]["faults"];
    assert_eq!(body["data"]["ok"], true, "{body}");

    let gearbox = |second: &str| {
        let car = clean_with(&[("0100", ENGINE), (LIST, "7E9 03 59 02 FF 00 00 00 00")]);
        let mut open = one_by_one(vec![car.answer(LIST, 2, second)]);
        let (config, modules) = (common::config("audi-mqb", None), ["gearbox".to_owned()]);
        let full = read::full_read(&config, &modules, &mut open, &mut |_| Ok(())).unwrap();
        value(&full)["faults"].clone()
    };
    let none = end("7E9 03 59 02 FF 00 00 00 00");
    assert_eq!(gearbox(&none)["state"], "whole", "{}", gearbox(&none));
    // But a code that it gives the whole car counts.
    let late = gearbox(&format!("{none}{}", end("7E9 04 43 01 07 00 00 00 00")));
    assert_eq!(
        late["data"]["stored"]["seen_once"],
        json!(["P0700"]),
        "{late}"
    );
}

#[test]
fn a_code_that_comes_while_a_module_is_read_reaches_the_lists_of_the_car() {
    let late = || {
        let second = format!("{}{}", end(AIRBAG_NONE), end(P0171));
        clean_with(&[(LIST, AIRBAG_NONE)]).answer(LIST, 2, &second)
    };
    assert_p0171_seen(&full_with(vec![late()], &["airbag"]));
    let report = report(vec![late()], &["airbag"]);
    let stored = check(&report, "stored fault codes");
    assert!(
        stored["answered"] == false && says(&stored["detail"], "1 code was"),
        "{stored}"
    );
    assert!(!report.to_string().contains("P0171"));
}

/// The list of the module is not known, and the code that came out of turn is shown.
fn assert_module_code_seen(full: &Value, code: &str) {
    let list = &full["modules"][0]["faults"];
    assert_eq!(list["state"], "incomplete", "{list}");
    assert_eq!(list["data"]["seen_once"][0]["code"], code, "{list}");
}

#[test]
fn a_code_of_a_module_counts_whatever_was_read_when_it_came() {
    // While the brakes are read, after the airbag was.
    let brakes = clean()
        .answer(LIST, 1, &end(AIRBAG_NONE))
        .answer(LIST, 2, &end(AIRBAG_NONE))
        .answer(LIST, 3, &end(ABS_NONE))
        .answer(LIST, 4, &format!("{}{}", end(ABS_NONE), end(AIRBAG_CODE)));
    let full = full_with(vec![brakes], &["airbag", "abs"]);
    assert_module_code_seen(&full, "B1003-55");
    // The airbag need not answer the whole car, so nobody misses it there.
    assert_eq!(full["faults"]["state"], "whole", "{}", full["faults"]);
    // While its own settings are read.
    let settings = format!("{}{}", end(COLOUR), end("664 07 59 02 FF 01 71 00 08"));
    let settings =
        clean_with(&[(LIST, "664 03 59 02 FF 00 00 00 00")]).answer("22A001", 1, &settings);
    assert_module_code_seen(&full_with(vec![settings], &["ivi"]), "P0171-00");
    // While the whole car was still being asked.
    let tests = format!("{}{}", end("7E8 06 46 00 00 00 00 00 00"), end(BODY_CODE));
    let tests = clean().answer("0600", 1, &tests);
    let body = clean_with(&[(LIST, BODY_NONE)]);
    assert_module_code_seen(&full_with(vec![tests, body], &["bsi"]), "B1003-55");
}

#[test]
fn a_code_that_comes_instead_of_the_identification_is_in_the_report() {
    let first = clean_with(&[("22F080", BODY_CODE)]);
    let second = clean_with(&[(LIST, BODY_NONE)]);
    let sent = second.sent();
    let report = report(vec![first, second], &["bsi"]);
    assert_eq!(count(&sent, LIST), 2);
    let list = check(&report, "module bsi fault codes");
    assert!(
        list["answered"] == false && says(&list["detail"], "1 code was"),
        "{list}"
    );
}

#[test]
fn an_identifier_that_a_module_gives_again_later_is_taken_back() {
    let kind = |last: &str| format!("652 10 08 62 F0 80 98 07 {last}\r652 21 24 80 00 00 00 00 00");
    let settings = "652 04 62 23 27 00 00 00 00";
    let car = clean_with(&[
        ("22F080", &kind("68")),
        (LIST, BODY_NONE),
        ("222327", settings),
    ]);
    let car = car.behind(LIST, 2, 100, &end(&kind("69")));
    let full = full_with(vec![car, clean()], &["bsi"]);
    let known = &full["modules"][0]["identification"];
    assert_eq!(known["state"], "incomplete", "{known}");
    let first = &known["data"]["identifiers"][0];
    assert_eq!(
        (&first["id"], &first["ok"]),
        (&json!("F080"), &json!(false))
    );
    assert!(known["data"]["variant"].is_null(), "{known}");
}

#[test]
fn nobody_calls_a_session_closed_that_may_be_open() {
    let config = common::with_session(psa(), "bsi");
    let refused = (LIST, "652 03 7F 19 7F 00 00 00 00");
    let silent = "NO DATA\r\r>652 02 50 03 00 00 00 00 00\r\r>";
    for answer in ["", "NO DATA\r\r>", silent] {
        let car = Late::new(car(&[refused])).answer("1003", 1, answer);
        let sent = car.sent();
        let error = read::module_faults(&config, Box::new(car), "bsi");
        let error = error.err().unwrap();
        assert!(
            error.contains("not known whether the module is in the extended session"),
            "{error}"
        );
        assert!(!error.contains("was not opened"), "{error}");
        let sent = sent.lock().unwrap();
        assert_eq!(sent.last().unwrap().1, "1003", "nothing after it");
    }
}

// ---- what is kept on the way, and when no unit answered ------------------------------------------

#[test]
fn a_reading_that_is_broken_off_has_every_code_that_came_before() {
    let frame = clean().answer("020000", 1, &end(P0171));
    assert_p0171_seen(&broken_off(vec![frame, clean()], |file| {
        file["freeze_frame"]["reason"] != file["vehicle"]["reason"]
    }));
    let live = clean().answer("010C", 1, &end(P0171));
    assert_p0171_seen(&broken_off(vec![live, clean()], |file| {
        file["live"]["data"].is_array()
    }));
}

#[test]
fn a_code_is_told_also_when_no_unit_answered_the_first_question() {
    let first = || clean().answer("0100", 1, &end(P0171));
    let silent = clean_with(&[("0100", "NO DATA")]);
    let sent = silent.sent();
    let found = full(vec![first(), silent]);
    assert_eq!((count(&sent, "0100"), count(&sent, "03")), (1, 0));
    assert_p0171_seen(&found);
    let stored = &found["faults"]["data"]["stored"];
    assert!(says(&stored["reason"], "first question failed"), "{stored}");
    assert_eq!(stored["readings"], 0, "{stored}");

    let pending = clean().answer("0100", 1, &end("7E8 04 47 01 01 71"));
    let found = &full(vec![pending])["faults"]["data"]["pending"];
    assert_eq!(found["seen_once"], json!(["P0171"]), "{found}");

    let found = report(vec![first()], &[]);
    let stored = check(&found, "stored fault codes");
    assert!(
        stored["answered"] == false && says(&stored["detail"], "1 code was"),
        "{stored}"
    );
    // Without a code there is nothing to say about lists that nobody asked for.
    let found = report(vec![clean_with(&[("0100", "NO DATA")])], &[]);
    let checks = found["checks"].as_array().unwrap();
    assert!(
        !checks
            .iter()
            .any(|check| says(&check["what"], "fault codes"))
    );
}

// ---- values ------------------------------------------------------------------------------------

const RANGES: [(&str, &str); 5] = [
    ("0100", "7E8 06 41 00 00 20 00 01 00"),
    ("0120", "7E8 06 41 20 00 00 00 01 00"),
    ("0140", "7E8 06 41 40 00 02 00 00 00"),
    ("014F", "7E8 06 41 4F 00 00 00 4D 00"),
    ("010B", "7E8 03 41 0B 7F 00 00 00 00"),
];
const OTHER_RANGE: &str = "7E8 06 41 4F 00 00 00 00 00";

#[test]
fn a_value_goes_with_the_scale_it_was_worked_out_with() {
    let names = ["intake_map".to_owned()];
    let live = |car: Late| value(&read::live(&psa(), Box::new(car), &names, 1).unwrap());
    let good = live(Late::new(car(&RANGES)));
    assert_eq!(good["readings"][0]["mean"], 383.49);
    let found = live(Late::new(car(&RANGES)).behind("010B", 1, 100, &end(OTHER_RANGE)));
    let pressure = &found["readings"][0];
    assert_eq!(pressure["state"], "error", "{pressure}");
    assert!(pressure["mean"].is_null(), "{pressure}");
    assert!(says(&pressure["reason"], "two answers"), "{pressure}");
}

/// The list says that there is no other scale, or that the value is not there. Then it comes once more and
/// says the opposite.
#[test]
fn a_value_goes_with_the_list_that_it_hangs_on() {
    let names = ["intake_map".to_owned()];
    let live = |answers: &[(&str, &str)], late: &str| {
        let car = Late::new(car(&[&RANGES[..], answers].concat()));
        let car = car.behind("010B", 1, 100, &end(late));
        value(&read::live(&psa(), Box::new(car), &names, 1).unwrap())["readings"][0].clone()
    };
    let offers_scale = RANGES[2].1;
    let without = ("0140", "7E8 06 41 40 00 00 00 00 00");
    let no_more = ("0120", "7E8 06 41 20 00 00 00 00 00");
    for list in [without, no_more] {
        assert_eq!(live(&[list], "")["mean"], 127.0);
        let found = live(&[list], offers_scale);
        assert_eq!(found["state"], "error", "{found}");
        assert!(found["mean"].is_null(), "{found}");
    }
    let absent = ("0100", "7E8 06 41 00 00 00 00 00 00");
    let names = ["intake_map".to_owned()];
    let car = Late::new(car(&[absent])).behind("0100", 2, 900, &end(RANGES[0].1));
    let found = value(&read::live(&psa(), Box::new(car), &names, 1).unwrap());
    assert_eq!(found["readings"][0]["state"], "error", "{found}");
}

#[test]
fn a_freeze_frame_goes_with_the_code_that_it_was_kept_for() {
    let frame = [
        ("020000", "7E8 07 42 00 00 40 10 00 00"),
        ("020200", "7E8 05 42 02 00 01 71 00 00"),
        ("020C00", "7E8 05 42 0C 00 1A F8 00 00"),
        ("0600", "7E8 06 46 00 00 00 00 00 00"),
    ];
    let speed = |full: &Value| full["freeze_frame"]["data"][1].clone();
    assert_eq!(
        speed(&full(vec![clean_with(&frame)]))["meaning"]["value"],
        1726.0
    );
    let none = end("7E8 05 42 02 00 00 00 00 00");
    let full = full(vec![clean_with(&frame).behind("0600", 1, 100, &none)]);
    let code = &full["freeze_frame"]["data"][0];
    assert!(
        code["raw"].is_null() && says(&code["reason"], "two answers"),
        "{code}"
    );
    let speed = speed(&full);
    assert!(
        speed["raw"] == "1A F8" && speed["meaning"].is_null(),
        "{speed}"
    );
    assert!(
        says(&speed["reason"], "whether a frame was kept"),
        "{speed}"
    );
}

/// One byte of the code is no code, and what is asked for besides may be zeros and no values.
#[test]
fn a_freeze_frame_without_a_readable_code_has_no_values() {
    let full = full(vec![clean_with(&[
        ("020000", "7E8 07 42 00 00 40 10 00 00"),
        ("020200", "7E8 04 42 02 00 00 00 00 00"),
        ("020C00", "7E8 05 42 0C 00 00 00 00 00"),
    ])]);
    let speed = &full["freeze_frame"]["data"][1];
    assert!(
        speed["raw"] == "00 00" && speed["meaning"].is_null(),
        "{speed}"
    );
    assert!(
        says(&speed["reason"], "whether a frame was kept"),
        "{speed}"
    );
}

#[test]
fn a_full_reading_keeps_only_the_bytes_of_a_value_without_its_scale() {
    let frame = [
        ("020000", "7E8 07 42 00 00 40 20 00 00"),
        ("020200", "7E8 05 42 02 00 01 71 00 00"),
        ("020B00", "7E8 04 42 0B 00 7F 00 00 00"),
        ("0600", "7E8 06 46 00 00 00 00 00 00"),
    ];
    let frame = [&frame[..], &RANGES].concat();
    let pressure = |full: &Value, part: &str| {
        let replies = full[part]["data"].as_array().unwrap();
        replies
            .iter()
            .find(|one| one["id"] == "0B")
            .unwrap()
            .clone()
    };
    let good = full(vec![clean_with(&frame)]);
    for part in ["live", "freeze_frame"] {
        assert_eq!(pressure(&good, part)["meaning"]["value"], 383.49, "{part}");
    }
    // The scale once more, or the list that offers it.
    for again in [OTHER_RANGE, RANGES[2].1] {
        let late = clean_with(&frame).behind("0600", 1, 100, &end(again));
        let found = full(vec![late]);
        for part in ["live", "freeze_frame"] {
            let one = pressure(&found, part);
            assert!(one["raw"] == "7F" && one["meaning"].is_null(), "{one}");
            assert!(says(&one["reason"], "scaling"), "{one}");
            assert_eq!(found[part]["state"], "incomplete", "{part}");
        }
    }
}

// ---- what kind of module it is --------------------------------------------------------------------

/// F080 of the multimedia unit, with its supplier and its variant.
fn f080(supplier: &str, variant: &str) -> String {
    let text =
        format!("62 F0 80 99 99 99 99 80 {supplier} 99 99 99 99 80 00 01 FF FF 00 01 {variant}");
    let data: Vec<&str> = text.split(' ').collect();
    let mut lines = vec![format!("664 10 {:02X} {}", data.len(), data[..6].join(" "))];
    for (index, chunk) in data[6..].chunks(7).enumerate() {
        lines.push(format!("664 2{} {}", index + 1, chunk.join(" ")));
    }
    lines.join("\r")
}

const COLOUR: &str = "664 04 62 A0 01 01 00 00 00";
const MIRRORING: &str = "664 04 62 A0 02 01 00 00 00";

/// An RCC that says at the very end that it is a NAC.
fn two_kinds(last: &str) -> Late {
    let rcc = f080("00 03", "00 00 04 34");
    let answers = [
        ("22F080", &rcc[..]),
        ("22A001", COLOUR),
        ("22A002", MIRRORING),
    ];
    let nac = end(&f080("00 0D", "00 00 31 13"));
    Late::new(car(&answers)).behind(last, 1, 100, &nac)
}

#[test]
fn zones_are_not_decoded_when_the_module_names_two_kinds() {
    let read = |config: &Config| {
        let car = Box::new(two_kinds("22A001"));
        value(&common::read_zones(config, car, "ivi", Some("A001")).unwrap())
    };
    let zones = read(&psa());
    assert_eq!(zones["complete"], false, "{zones}");
    let zone = &zones["zones"][0];
    assert_eq!(zone["ok"], false, "{zone}");
    assert_eq!(zone["fields"], json!([]), "{zone}");
    assert_eq!(
        zone["raw"], "01",
        "the bytes are what the module said: {zone}"
    );
    assert!(says(&zone["reason"], "F080"), "{zone}");
    assert!(zones["definitions"]["variant"].is_null(), "{zones}");

    // A person who named the kind is told, and the choice stays theirs.
    let named = common::config("psa-aee2010", Some("RCC"));
    let zones = read(&named);
    assert_eq!(zones["zones"][0]["fields"][0]["decoded"], "Blue", "{zones}");
    assert!(zones["notes"].to_string().contains("F080"), "{zones}");
}

#[test]
fn a_backup_names_no_kind_when_the_module_names_two() {
    let dir = scratch("two-kinds");
    let car = Box::new(two_kinds("22A002"));
    let written = read::save_backup(&psa(), car, "ivi", &dir).unwrap();
    let file: Value = serde_json::from_slice(&std::fs::read(&written.file).unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!written.complete);
    assert!(value(&written)["notes"].to_string().contains("F080"));
    assert!(file["definitions"].is_null(), "{file}");
    assert_eq!(file["zones"][0]["raw"], "01", "{file}");
    let identification = &file["identification"][0];
    assert!(identification["raw"].is_null(), "{identification}");
}

// ---- limits that hold over connections ---------------------------------------------------------

#[test]
fn a_list_of_a_full_reading_is_one_question() {
    let busy = "7E8 03 7F 09 21 00 00 00 00\r7E8 06 49 00 54 40 00 00 00";
    let car = clean_with(&[("0900", busy)]);
    let sent = car.sent();
    let found = full(vec![car]);
    assert_eq!(
        found["vehicle"]["state"], "not read",
        "{}",
        found["vehicle"]
    );
    assert_eq!(count(&sent, "0900"), 4);

    // Also when the connection breaks in between.
    let sent = Times::default();
    let breaks = |nth| {
        let car = clean_with(&[("0900", busy)]).log_into(&sent);
        car.answer("0900", nth, &end("STOPPED"))
    };
    full(vec![breaks(3), breaks(3), breaks(3)]);
    assert_eq!(count(&sent, "0900"), 4);
}

/// Busy each time, or busy and an answer at once: the first question is asked four times and not eight, also
/// over a second connection.
#[test]
fn the_first_question_of_a_full_reading_is_one_question() {
    const BUSY: &str = "7E8 03 7F 01 21 00 00 00 00";
    let first_step = |cars| broken_off(cars, |file| file["adapter"]["data"].is_object());
    let both = format!("{BUSY}\r7E8 06 41 00 00 10 00 00 00");
    for answer in [BUSY, &both] {
        let car = clean_with(&[("0100", answer)]);
        let sent = car.sent();
        first_step(vec![car]);
        assert_eq!(count(&sent, "0100"), 4);
        assert_eq!(count(&sent, "ATZ"), 1, "nothing is set up for nothing");
    }
    let sent = Times::default();
    let breaks = |nth| {
        let car = clean_with(&[("0100", BUSY)]).log_into(&sent);
        car.answer("0100", nth, &end("STOPPED"))
    };
    first_step(vec![breaks(2), breaks(6)]);
    assert_eq!(count(&sent, "0100"), 4);
}

#[test]
fn a_new_connection_does_not_shorten_the_pause_between_two_readings() {
    let second = clean();
    let sent = second.sent();
    let full = full(vec![breaks_in_the_first_round(), second]);
    assert_eq!(full["faults"]["data"]["stored"]["ok"], true);
    // On this clock an answer takes a second, and connecting itself no time at all.
    let ready = when(&sent, "0100")[1] + Duration::from_secs(1);
    let pause = when(&sent, "03")[0] - ready;
    assert!(pause >= Duration::from_millis(1500), "only {pause:?}");
}

/// Breaks when something is awaited after the first list of codes has come.
struct Breaks {
    car: Late,
    given: bool,
    command: &'static str,
}

impl Transport for Breaks {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.car.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        if self.given && !timeout.is_zero() {
            return Err(io::Error::other("connection reset"));
        }
        let piece = self.car.receive(timeout)?;
        self.given = piece.is_some() && count(&self.car.sent(), self.command) > 0;
        Ok(piece)
    }
    fn source(&self) -> Source {
        self.car.source()
    }
}

#[test]
fn why_there_was_no_second_reading_is_said() {
    let none = (LIST, "644 03 59 02 FF 00 00 00 00");
    let car = Box::new(Breaks {
        car: Late::new(car(&[none])),
        given: false,
        command: LIST,
    });
    let found = value(&read::module_faults(&psa(), car, "airbag").unwrap());
    assert_eq!(
        (&found["ok"], &found["readings"]),
        (&json!(false), &json!(1))
    );
    assert!(says(&found["reason"], "connection reset"), "{found}");

    let car = Box::new(Breaks {
        car: clean(),
        given: false,
        command: "0A",
    });
    let found = value(&read::faults(&psa(), car).unwrap());
    let stored = &found["stored"];
    assert_eq!(
        (&stored["ok"], &stored["readings"]),
        (&json!(false), &json!(1))
    );
    assert!(says(&stored["reason"], "connection reset"), "{stored}");
}

// ---- how it is told ------------------------------------------------------------------------------

#[test]
fn one_code_in_two_states_is_one_code() {
    let first = "644 07 59 02 FF 90 03 55 08";
    let second = end(&first.replace("55 08", "55 28"));
    let car = clean_with(&[(LIST, first)]).answer(LIST, 2, &second);
    let report = report(vec![car], &["airbag"]);
    let codes = check(&report, "module airbag fault codes");
    assert!(says(&codes["detail"], "1 code was"), "{codes}");
}
