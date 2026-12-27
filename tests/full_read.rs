//! `argamak full-read`: everything a car lets anybody read, in one private file. The file is whole and
//! belongs to one person, so nothing in it is hidden; everything beside it stays masked.

mod common;

use argamak::car::{Config, Recording};
use argamak::common::Source;
use argamak::link::{Line, Transport};
use argamak::read;
use common::{Desk, Log, assert_hidden, car, config, psa, scratch, vehicle};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, io};

const VIN: &str = "TEST0000000000001";
const SERIAL: &str = "SIMSN000000042";

fn file(desk: &Desk) -> Value {
    serde_json::from_slice(&fs::read(desk.0.join("full.json")).unwrap()).unwrap()
}

#[test]
fn one_command_puts_everything_into_a_private_file_and_nothing_of_it_on_the_screen() {
    let desk = Desk::new("full-cli");
    let output = desk.run(&[
        "--profile",
        "psa-aee2010",
        "full-read",
        "--out",
        "full.json",
        "--module",
        "bsi",
        "--module",
        "abs",
    ]);
    // The simulated body computer has a zone that refuses and one that is silent.
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(3), "{said}");
    let mode = fs::metadata(desk.0.join("full.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = file(&desk).to_string();
    for part in [VIN, "P0171", "lamp_on", "B1003-55", "C1234-56"] {
        assert!(text.contains(part), "{part} is missing in {text}");
    }
    let screen = String::from_utf8_lossy(&output.stdout).into_owned() + &said;
    for secret in [VIN, SERIAL, "P0171"] {
        assert_hidden(&screen, secret.as_bytes());
    }
    assert!(
        screen.contains("full.json") && screen.contains("source: simulator"),
        "{screen}"
    );
}

// ---- the operation ---------------------------------------------------------------------

/// Writes down what goes over a link, with the number of the connection before it.
struct Listed {
    link: Box<dyn Transport>,
    number: usize,
    log: Log,
}

impl Transport for Listed {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        let text = format!("{} {}", self.number, line.text());
        self.log.lock().unwrap().push(text);
        self.link.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.link.receive(timeout)
    }
    fn source(&self) -> Source {
        self.link.source()
    }
}

/// Reads a car that gives these answers. Gives the file, and what was sent on which connection.
fn read_with(
    config: &Config,
    modules: &[&str],
    misbehave: &[(&str, &str)],
) -> (Value, Vec<String>) {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    let log = Log::default();
    let mut number = 0;
    let mut open = || {
        number += 1;
        let (link, log) = (vehicle(misbehave) as Box<dyn Transport>, log.clone());
        Ok(Box::new(Listed { link, number, log }) as Box<dyn Transport>)
    };
    let full = read::full_read(config, &modules, &mut open, &mut |_| Ok(())).unwrap();
    let sent = log.lock().unwrap().clone();
    (serde_json::to_value(&full).unwrap(), sent)
}

/// What one unit answered to one request in a part.
fn one<'a>(full: &'a Value, part: &str, unit: &str, id: &str) -> &'a Value {
    let replies = full[part]["data"].as_array().unwrap();
    let found = replies
        .iter()
        .find(|one| one["control_unit"] == unit && one["id"] == id);
    found.unwrap_or_else(|| panic!("{part} has no {id} of {unit}: {full:#}"))
}

#[test]
fn every_part_of_a_healthy_car_is_whole() {
    let (full, sent) = read_with(&psa(), &[], &[]);
    for part in [
        "adapter",
        "faults",
        "warning_light",
        "live",
        "freeze_frame",
        "vehicle",
        "test_results",
    ] {
        assert_eq!(
            full[part]["state"], "whole",
            "{part}: {}",
            full[part]["reason"]
        );
    }
    assert_eq!(
        (&full["finished"], &full["source"]),
        (&json!(true), &json!("vehicle"))
    );
    assert_eq!(
        one(&full, "vehicle", "7E8", "02")["meaning"]["items"],
        json!([VIN])
    );
    assert_eq!(
        one(&full, "freeze_frame", "7E8", "02")["meaning"]["frame_kept_for"],
        "P0171"
    );
    assert_eq!(
        one(&full, "freeze_frame", "7E8", "0C")["meaning"]["value"],
        1726.0
    );
    assert_eq!(
        one(&full, "warning_light", "7E8", "01")["meaning"]["lamp_on"],
        true
    );
    assert_eq!(
        one(&full, "live", "7E8", "11")["meaning"]["name"],
        "throttle_position"
    );
    assert_eq!(
        one(&full, "test_results", "7E8", "21")["meaning"]["tests"][0]["passed"],
        false
    );
    // One connection, and nothing but reading on it.
    let allowed = ["AT", "01", "02", "03", "06", "07", "09", "0A"];
    for line in &sent {
        let line = line.strip_prefix("1 ").expect("one connection is enough");
        assert!(
            allowed.iter().any(|start| line.starts_with(start)),
            "{line}"
        );
    }
}

#[test]
fn a_request_that_breaks_the_connection_costs_only_its_own_answer() {
    let (full, sent) = read_with(&psa(), &[], &[("010C", "STOPPED"), ("0904", "BUS BUSY")]);
    let rpm = one(&full, "live", "7E8", "0C");
    assert!(rpm["raw"].is_null() && rpm["reason"].as_str().unwrap().contains("STOPPED"));
    assert_eq!(full["live"]["state"], "incomplete");
    for (part, id) in [
        ("live", "0D"),
        ("live", "42"),
        ("vehicle", "02"),
        ("vehicle", "06"),
    ] {
        assert!(
            one(&full, part, "7E8", id)["raw"].is_string(),
            "{part} {id}"
        );
    }
    assert_eq!(full["test_results"]["state"], "whole");
    // Nothing more goes over a connection after that, and the request is not repeated.
    for (broken, connection) in [("010C", "1 "), ("0904", "2 ")] {
        let after = sent
            .iter()
            .skip_while(|line| !line.ends_with(broken))
            .skip(1);
        let after: Vec<&String> = after.collect();
        assert!(
            !after.iter().any(|line| line.starts_with(connection)),
            "{after:?}"
        );
        assert!(
            !after.iter().any(|line| line.ends_with(broken)),
            "{after:?}"
        );
    }
}

#[test]
fn a_connection_that_breaks_again_and_again_costs_only_its_own_part() {
    let broken = ["0104", "0105", "0106", "0107"].map(|request| (request, "STOPPED"));
    let (full, _) = read_with(&psa(), &["abs"], &broken);
    let reason = |id: &str| {
        one(&full, "live", "7E8", id)["reason"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(reason("06").contains("STOPPED") && reason("07").contains("not tried"));
    // The vehicle number has a reading of its own.
    for part in ["freeze_frame", "vehicle", "test_results"] {
        assert_eq!(full[part]["state"], "whole", "{part}");
    }
    assert_eq!(full["modules"][0]["faults"]["state"], "whole");
    assert_eq!(full["finished"], true);

    // Bad ones here and there are no reason to stop: something came in between.
    let odd = ["0104", "0106", "010B", "010D", "010F"].map(|request| (request, "STOPPED"));
    let (full, _) = read_with(&psa(), &[], &odd);
    assert!(one(&full, "live", "7E8", "42")["raw"].is_string());
}

#[test]
fn a_silent_car_is_asked_twice_and_never_for_its_number() {
    let (full, sent) = read_with(&psa(), &[], &[("0100", "NO DATA")]);
    for part in [
        "faults",
        "warning_light",
        "live",
        "freeze_frame",
        "vehicle",
        "test_results",
    ] {
        assert_eq!(full[part]["state"], "not read", "{part}");
        assert!(
            full[part]["reason"].as_str().unwrap().contains("NO DATA"),
            "{part}"
        );
    }
    let requests = sent.iter().filter(|line| !line.contains(" AT"));
    assert_eq!(requests.collect::<Vec<_>>(), ["1 0100", "1 0100"]);
}

/// One lost frame must not cost a whole part.
#[test]
fn a_list_that_came_damaged_is_asked_for_once_more() {
    for (request, reply) in [
        ("0100", "7E8 06 41 00"),
        ("0900", "7E8 06 49 00 54"),
        ("0600", "BUFFER FULL"),
        ("0120", "STOPPED"),
        ("020000", "7E8 03 7F 02 78 00 00 00 00"),
    ] {
        let mut first = Some(());
        let mut open = || {
            let mut link = car(&[]);
            if first.take().is_some() {
                link.answer_first(request, reply);
            }
            Ok(link as Box<dyn Transport>)
        };
        let full = read::full_read(&psa(), &[], &mut open, &mut |_| Ok(())).unwrap();
        let full = serde_json::to_value(&full).unwrap();
        for part in [
            "adapter",
            "faults",
            "live",
            "freeze_frame",
            "vehicle",
            "test_results",
        ] {
            assert_eq!(
                full[part]["state"], "whole",
                "{request} {part}: {}",
                full[part]["reason"]
            );
        }
    }
    // A clear refusal is an answer, and is not asked for again.
    let (_, sent) = read_with(&psa(), &[], &[("0600", "7E8 03 7F 06 11 00 00 00 00")]);
    assert_eq!(
        sent.iter().filter(|line| line.ends_with(" 0600")).count(),
        1
    );
}

#[test]
fn one_bad_answer_does_not_cost_all_lists_of_codes() {
    let mut first = Some(());
    let mut open = || {
        let mut link = car(&[]);
        if first.take().is_some() {
            link.answer_first("03", "STOPPED");
        }
        Ok(link as Box<dyn Transport>)
    };
    let full = read::full_read(&psa(), &[], &mut open, &mut |_| Ok(())).unwrap();
    let full = serde_json::to_value(&full).unwrap();
    assert_eq!(
        full["faults"]["state"], "whole",
        "{}",
        full["faults"]["reason"]
    );
    assert_eq!(full["faults"]["data"]["stored"]["codes"], json!(["P0171"]));
    // One that stays bad keeps what the other lists gave.
    let (full, _) = read_with(&psa(), &[], &[("0A", "NO DATA")]);
    assert_eq!(full["faults"]["state"], "incomplete");
    assert_eq!(full["faults"]["data"]["stored"]["codes"], json!(["P0171"]));
}

#[test]
fn a_damaged_list_of_another_unit_is_asked_for_once_more_too() {
    let mut open = || {
        let mut link = car(&[
            (
                "0900",
                "7E8 06 49 00 54 40 00 00 00\r7E9 06 49 00 10 00 00 00 00",
            ),
            (
                "0904",
                "7E9 10 13 49 04 01 47 45 41\r7E9 21 52 42 4F 58 00 00 00\r7E9 22 00 00 00 00 00 00 00",
            ),
        ]);
        link.answer_first("0900", "7E8 06 49 00 54 40 00 00 00\r7E9 06 49 00");
        Ok(link as Box<dyn Transport>)
    };
    let full = read::full_read(&psa(), &[], &mut open, &mut |_| Ok(())).unwrap();
    let full = serde_json::to_value(&full).unwrap();
    assert_eq!(
        one(&full, "vehicle", "7E9", "04")["meaning"]["items"],
        json!(["GEARBOX"])
    );
}

/// A new connection over Bluetooth takes many seconds, so there is an end to them also when something
/// good comes in between.
#[test]
fn a_part_makes_only_so_many_connections() {
    let half = |id: &str| format!("7E8 03 41 {id} 40 00 00 00 00\r7E9 02 41 {id} 00 00 00 00 00");
    let ids = ["04", "05", "06", "07", "0B", "0D", "0E", "0F", "11"];
    let answers: Vec<(String, String)> =
        ids.iter().map(|id| (format!("01{id}"), half(id))).collect();
    let answers: Vec<(&str, &str)> = answers.iter().map(|(a, b)| (&a[..], &b[..])).collect();
    let (full, sent) = read_with(&psa(), &[], &answers);
    let last = sent
        .last()
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!((5..=8).contains(&last), "{last} connections");
    assert!(one(&full, "live", "7E8", "04")["raw"].is_string());
    assert!(
        one(&full, "live", "7E8", "42")["reason"]
            .as_str()
            .unwrap()
            .contains("not tried")
    );
    assert_eq!(full["vehicle"]["state"], "whole");
}

#[test]
fn zeros_of_a_frame_that_was_not_kept_are_no_values() {
    // This car counts its padding, so its empty code has more than two bytes.
    let padded = [("020200", "7E8 07 42 02 00 00 00 AA AA")];
    let (full, _) = read_with(&psa(), &[], &padded);
    assert_eq!(full["freeze_frame"]["data"].as_array().unwrap().len(), 1);
    // And when nobody knows whether one was kept, only the bytes are given.
    let (full, _) = read_with(
        &psa(),
        &[],
        &[
            ("020200", "NO DATA"),
            ("020C00", "7E8 05 42 0C 00 00 00 00 00"),
        ],
    );
    let speed = one(&full, "freeze_frame", "7E8", "0C");
    assert!(
        speed["raw"] == "00 00" && speed["meaning"].is_null(),
        "{speed}"
    );
    assert!(
        speed["reason"].as_str().unwrap().contains("whether"),
        "{speed}"
    );
}

#[test]
fn without_a_stored_code_there_is_no_freeze_frame() {
    let none = [("020200", "7E8 05 42 02 00 00 00 00 00")];
    let (full, sent) = read_with(&psa(), &[], &none);
    let frame = &full["freeze_frame"];
    assert_eq!(frame["state"], "whole");
    // Zeros that no car has measured are not even asked for.
    assert_eq!(frame["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        frame["data"][0]["meaning"],
        json!({ "frame_kept_for": null })
    );
    assert!(
        !sent.iter().any(|line| line.ends_with("020C00")),
        "{sent:?}"
    );

    let (full, _) = read_with(
        &psa(),
        &[],
        &[
            ("020000", "NO DATA"),
            ("0600", "7E8 03 7F 06 11 00 00 00 00"),
        ],
    );
    assert_eq!(full["freeze_frame"]["state"], "not read");
    assert!(
        full["test_results"]["reason"]
            .as_str()
            .unwrap()
            .contains("not supported")
    );
    assert_eq!(full["vehicle"]["state"], "whole");
}

#[test]
fn a_value_whose_scaling_is_not_known_keeps_its_bytes_only() {
    // The list says that there is a parameter 4F, which then does not come.
    let scaled = ("0140", "7E8 06 41 40 40 02 00 00 00");
    let (full, _) = read_with(&psa(), &[], &[scaled, ("014F", "NO DATA")]);
    let pressure = one(&full, "live", "7E8", "0B");
    assert!(
        pressure["raw"].is_string() && pressure["meaning"].is_null(),
        "{pressure}"
    );
    assert!(pressure["reason"].as_str().unwrap().contains("scaling"));

    let (full, _) = read_with(
        &psa(),
        &[],
        &[
            scaled,
            ("014F", "7E8 06 41 4F 00 00 00 4D 00"),
            ("010B", "7E8 03 41 0B 7F 00 00 00 00"),
        ],
    );
    assert_eq!(one(&full, "live", "7E8", "0B")["meaning"]["value"], 383.49);
}

#[test]
fn each_unit_answers_for_itself() {
    let two = [
        (
            "0900",
            "7E8 06 49 00 40 00 00 00 00\r7E9 06 49 00 14 00 00 00 00",
        ),
        (
            "0904",
            "7E9 10 13 49 04 01 47 45 41\r7E9 21 52 42 4F 58 00 00 00\r7E9 22 00 00 00 00 00 00 00",
        ),
        // Nobody listed it for 7E8, and 7E9 does not give it.
        ("0906", "7E8 07 49 06 01 00 00 00 01"),
    ];
    let (full, _) = read_with(&psa(), &[], &two);
    assert_eq!(
        one(&full, "vehicle", "7E9", "04")["meaning"]["items"],
        json!(["GEARBOX"])
    );
    assert!(
        one(&full, "vehicle", "7E9", "06")["reason"]
            .as_str()
            .unwrap()
            .contains("NO DATA")
    );
    assert_eq!(full["vehicle"]["data"].as_array().unwrap().len(), 3);
    assert_eq!(full["vehicle"]["state"], "incomplete");
}

#[test]
fn a_list_that_breaks_off_is_said_and_what_it_gave_is_read() {
    let (full, _) = read_with(&psa(), &[], &[("0120", "NO DATA")]);
    assert_eq!(full["live"]["state"], "incomplete");
    assert!(
        full["live"]["reason"]
            .as_str()
            .unwrap()
            .contains("from 20 on")
    );
    assert!(one(&full, "live", "7E8", "0C")["raw"].is_string());
}

// ---- modules -----------------------------------------------------------------------------

#[test]
fn only_named_modules_are_asked_and_a_safety_module_stays_in_its_session() {
    let (full, sent) = read_with(&psa(), &["bsi", "abs"], &[]);
    let body = &full["modules"][0];
    let identifiers = body["identification"]["data"]["identifiers"]
        .as_array()
        .unwrap();
    let serial = identifiers.iter().find(|one| one["id"] == "F18C").unwrap();
    assert!(
        serial["raw"].as_str().unwrap().starts_with("53 49 4D"),
        "{serial}"
    );
    assert_eq!(body["faults"]["data"]["codes"][0]["code"], "B1003-55");
    assert!(body["settings"]["data"]["zones"].as_array().unwrap().len() > 5);
    let brakes = &full["modules"][1];
    assert_eq!(brakes["identification"]["state"], "not offered");
    assert_eq!(brakes["settings"]["state"], "not offered");

    let headers = |line: &&String| line.contains("ATSH") && !line.ends_with("7DF");
    let mut asked: Vec<&str> = sent.iter().filter(headers).map(|line| &line[7..]).collect();
    asked.dedup();
    assert_eq!(asked, ["752", "6AD"]);
    let of_brakes = sent.iter().skip_while(|line| !line.ends_with("ATSH 6AD"));
    let of_brakes: Vec<&String> = of_brakes.filter(|line| !line.contains(" AT")).collect();
    assert_eq!(of_brakes, ["1 190209", "1 190209"]);
}

/// A refusal can open the extended session, so what every unit has is asked for before that.
#[test]
fn the_serial_number_is_read_before_what_a_unit_may_refuse() {
    let (_, sent) = read_with(&psa(), &["bsi"], &[]);
    let at = |wanted: &str| sent.iter().position(|line| line.ends_with(wanted)).unwrap();
    assert!(at("22F18C") < at("222901") && at("22F190") < at("222901"));
}

#[test]
fn a_volvo_module_gives_only_its_fixed_list() {
    let (full, sent) = read_with(&config("volvo-spa", None), &["cem"], &[]);
    let read: Vec<&str> = sent
        .iter()
        .filter_map(|line| line.split_once(" 22"))
        .map(|(_, id)| id)
        .collect();
    assert_eq!(read, ["F120", "F12A", "F12E", "F18C"]);
    assert_eq!(full["modules"][0]["identification"]["state"], "whole");
    assert_eq!(full["modules"][0]["settings"]["state"], "not offered");
}

#[test]
fn settings_without_definitions_are_not_a_failure() {
    let mut config = psa();
    config.zones_dir = None;
    let (full, _) = read_with(&config, &["bsi"], &[]);
    assert_eq!(full["modules"][0]["settings"]["state"], "not offered");
    config.zones_dir = Some("/argamak/no/such/place".into());
    let (full, _) = read_with(&config, &["bsi"], &[]);
    assert_eq!(full["modules"][0]["settings"]["state"], "not read");
}

// ---- the file, the recording and a reading that ends early ----------------------------------------

#[test]
fn a_reading_that_is_broken_off_leaves_what_it_had() {
    let mut kept = Value::Null;
    let mut steps = 0;
    let mut keep = |full: &read::FullRead| {
        steps += 1;
        kept = serde_json::to_value(full).unwrap();
        match steps {
            3 => Err("the disk is full".to_owned()),
            _ => Ok(()),
        }
    };
    let log = Log::default();
    let mut open = || {
        let (link, log) = (car(&[]) as Box<dyn Transport>, log.clone());
        Ok(Box::new(Listed {
            link,
            number: 1,
            log,
        }) as Box<dyn Transport>)
    };
    let error = read::full_read(&psa(), &[], &mut open, &mut keep)
        .err()
        .unwrap();
    assert!(error.contains("full"), "{error}");
    assert_eq!(
        (&kept["finished"], &kept["faults"]["state"]),
        (&json!(false), &json!("whole"))
    );
    assert!(
        kept["live"]["reason"]
            .as_str()
            .unwrap()
            .contains("did not get this far")
    );
    // What cannot be kept is not asked for either.
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|line| line.ends_with("0101"))
    );
}

#[test]
fn a_recording_of_it_hides_what_the_file_holds() {
    let config = psa();
    let file = scratch("full-record").join("talk.txt");
    let recording = Recording::create(&file, &config).unwrap();
    let mut open = || Ok(recording.wrap(vehicle(&[])));
    let modules = ["bsi".to_owned()];
    read::full_read(&config, &modules, &mut open, &mut |_| Ok(())).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    fs::remove_dir_all(file.parent().unwrap()).unwrap();
    assert!(
        text.contains("> 0902\n") && text.contains("7E8 10 14 49 02 xx xx xx xx"),
        "{text}"
    );
    for secret in [VIN, SERIAL, "SIMCALIBRATION01", "EngineControl"] {
        assert_hidden(&text, secret.as_bytes());
    }
    // Kept values and test results are like live values and stay.
    assert!(
        text.contains("42 0C 00 1A F8") && text.contains("46 21 80 24 01 2C"),
        "{text}"
    );
    assert!(text.contains("49 00 54 40"), "{text}");
}

#[test]
fn a_try_that_opened_nothing_leaves_no_file_in_the_way() {
    let desk = Desk::new("full-again");
    fs::write(desk.0.join("talk.txt"), "mine").unwrap();
    let taken = desk.run(&["--record", "talk.txt", "full-read", "--out", "full.json"]);
    assert_eq!(taken.status.code(), Some(1));
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "full-read",
        "--out",
        "full.json",
    ];
    assert_eq!(desk.run(&port).status.code(), Some(1));
    // The same name can be used for the next try, as docs/FIRST_READ.md says.
    let again = desk.run(&["--record", "other.txt", "full-read", "--out", "full.json"]);
    assert_eq!(
        again.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert_eq!(
        fs::read_dir(&desk.0).unwrap().count(),
        3,
        "nothing else is left behind"
    );
}

#[test]
fn an_unknown_unit_is_said_on_the_screen_without_its_bytes() {
    let unknown = (
        "22F080",
        "652 10 09 62 F0 80 12 34 56\r652 21 78 90 AB 00 00 00 00",
    );
    let mut open = || Ok(vehicle(&[unknown]) as Box<dyn Transport>);
    let full = read::full_read(&psa(), &["bsi".into()], &mut open, &mut |_| Ok(())).unwrap();
    let shown = serde_json::to_string(&full.summary(std::path::Path::new("x"))).unwrap();
    assert!(
        shown.contains("not identified") && !shown.contains("12 34 56"),
        "{shown}"
    );
    assert!(serde_json::to_string(&full).unwrap().contains("12 34 56"));
}

#[test]
fn a_wrong_name_or_a_file_that_is_there_stops_it_before_anything_is_opened() {
    let desk = Desk::new("full-names");
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "full-read",
        "--out",
        "full.json",
    ];
    let output = desk.run(&[&port[..], &["--module", "gearbox"]].concat());
    assert_eq!(output.status.code(), Some(1));
    assert!(!desk.0.join("full.json").exists());

    fs::write(desk.0.join("full.json"), "mine").unwrap();
    let output = desk.run(&port);
    assert!(String::from_utf8_lossy(&output.stderr).contains("already"));
    assert_eq!(
        fs::read_to_string(desk.0.join("full.json")).unwrap(),
        "mine"
    );
}

#[test]
fn an_adapter_that_cannot_be_opened_again_costs_the_rest_and_not_what_was_read() {
    let first = Arc::new(Mutex::new(Some(vehicle(&[("0105", "STOPPED")]))));
    let mut open = || match first.lock().unwrap().take() {
        Some(car) => Ok(car as Box<dyn Transport>),
        None => Err("the adapter is gone".to_owned()),
    };
    let full = read::full_read(&psa(), &["abs".into()], &mut open, &mut |_| Ok(())).unwrap();
    let full = serde_json::to_value(&full).unwrap();
    assert!(one(&full, "live", "7E8", "04")["raw"].is_string());
    assert!(
        one(&full, "live", "7E8", "06")["reason"]
            .as_str()
            .unwrap()
            .contains("gone")
    );
    assert_eq!(full["faults"]["state"], "whole");
    assert!(
        full["modules"][0]["faults"]["reason"]
            .as_str()
            .unwrap()
            .contains("gone")
    );
}
