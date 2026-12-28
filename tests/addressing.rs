//! Control units that are told apart by an address in the first data byte, as BMW and MINI do on F
//! and G series cars: one identifier for every request (6F1), and replies that begin with the
//! tester's byte F1. The units here are made up, like everything the simulator says.

mod common;

use argamak::car::{Config, Recording, Session};
use argamak::common::Source;
use argamak::link::sim::Simulator;
use argamak::link::{Line, Transport};
use argamak::read;
use common::{
    Desk, Log, Vehicle, assert_hidden, car, config, logged, scratch, sent_after, times, vehicle,
};
use std::io;
use std::time::Duration;

const VIN: &[u8] = b"TEST0000000000001";
const SERIAL: &[u8] = b"SIMBMW12SERIAL";

fn bmw() -> Config {
    config("bmw-fg", None)
}

/// What was asked of the car.
fn requests(log: &Log) -> Vec<String> {
    let log = log.lock().unwrap();
    log.iter()
        .filter(|line| !line.starts_with("AT"))
        .cloned()
        .collect()
}

// ---- asking a unit -------------------------------------------------------------------

#[test]
fn a_unit_is_asked_with_its_address_and_identified() {
    let (car, log) = logged(&[]);
    let found = read::identify(&bmw(), car, "engine", false).unwrap();
    assert!(found.complete, "{:?}", found.notes);
    let ids: Vec<&str> = found.identifiers.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["F101", "F150", "F18C"]);
    // Only the serial number is hidden.
    let masked: Vec<bool> = found.identifiers.iter().map(|i| i.masked).collect();
    assert_eq!(masked, [false, false, true]);
    assert!(found.identifiers[0].raw.is_some());

    for command in [
        "ATSH 6F1",
        "ATCRA 612",
        "ATFCSH 6F1",
        "ATFCSD 12300000",
        "ATFCSM 1",
    ] {
        assert_eq!(times(&log, command), 1, "{command}");
    }
    assert_eq!(requests(&log), ["22F101", "22F150", "22F18C"]);
    // The address is on before the first question, and off when the unit is left.
    let after = sent_after(&log, "ATCEA 12");
    assert!(after.iter().any(|line| line == "22F101"), "{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("ATCEA"));

    // A person who asks for it sees both.
    let shown = read::identify(&bmw(), common::car(&[]), "engine", true).unwrap();
    assert!(shown.identifiers[2].raw.is_some());
    // A reply over several frames, put together: more than one frame could hold.
    let long = shown.identifiers[0].raw.as_deref().unwrap();
    assert!(long.split(' ').count() > 12, "{long}");
}

#[test]
fn every_bmw_unit_answers_in_the_simulator() {
    let config = bmw();
    assert!(!config.profile.modules.is_empty());
    for module in &config.profile.modules {
        let name = &module.name;
        assert!(module.address.is_some(), "{name}");
        let faults = read::module_faults(&config, car(&[]), name).unwrap();
        assert!(faults.ok, "{name}: {:?}", faults.reason);
        if !module.identify.is_empty() {
            let found = read::identify(&config, car(&[]), name, false).unwrap();
            assert!(found.complete, "{name}: {:?}", found.notes);
        }
    }
}

#[test]
fn an_adapter_without_the_command_says_so_and_asks_nothing() {
    // An old clone answers a command it does not know with a question mark.
    let (car, log) = logged(&[("ATCEA 12", "?")]);
    let error = read::identify(&bmw(), car, "engine", false).err().unwrap();
    assert!(error.contains("cannot reach single"), "{error}");
    assert!(error.contains("Standard"), "{error}");
    assert!(requests(&log).is_empty(), "{:?}", log.lock().unwrap());
    // Nothing at all is sent after the refused command.
    assert!(sent_after(&log, "ATCEA 12").is_empty());

    // Standard fault codes still work with it.
    let faults = read::faults(&bmw(), common::car(&[("ATCEA 12", "?")])).unwrap();
    assert!(faults.stored.ok);
}

#[test]
fn a_frame_without_the_testers_byte_is_not_the_answer() {
    for reply in [
        "612 05 62 F1 50 11 22 00 00",
        "612 10 0A 62 F1 50 11 22 33\r612 21 44 55 66 77 00 00 00",
        // the byte is there on the first frame only
        "612 F1 10 0E 62 F1 50 11 22\r612 21 33 44 55 66 77 88 99",
    ] {
        let (car, log) = logged(&[("22F150", reply)]);
        let found = read::identify(&bmw(), car, "engine", false).unwrap();
        let one = &found.identifiers[1];
        assert!(!one.ok && one.raw.is_none(), "{reply}");
        let reason = one.reason.as_deref().unwrap();
        assert!(reason.contains("F1"), "{reply}: {reason}");
        // The adapter does not behave as it should, so nothing more is asked.
        assert_eq!(times(&log, "22F18C"), 0, "{reply}");
    }
}

#[test]
fn a_damaged_reply_is_refused() {
    let cases = [
        // a single frame holds at most six bytes behind the address
        "612 F1 07 62 F1 50 11 22 33",
        // a long reply that would fit into one frame
        "612 F1 10 06 62 F1 50 11 22",
        // the first frame has lost a byte
        "612 F1 10 0E 62 F1 50 11\r612 F1 21 33 44 55 66 77 88",
        // a frame is missing
        "612 F1 10 0E 62 F1 50 11 22\r612 F1 22 33 44 55 66 77 88",
        // the frames are in the wrong order
        "612 F1 10 0E 62 F1 50 11 22\r612 F1 22 99 AA BB 00 00 00\r612 F1 21 33 44 55 66 77 88",
        // the last frame is too short
        "612 F1 10 0E 62 F1 50 11 22\r612 F1 21 33 44 55 66 77 88\r612 F1 22 99 AA",
        // an identifier that was not asked for
        "612 F1 05 62 F1 01 11 22 00",
    ];
    for reply in cases {
        let found = read::identify(&bmw(), car(&[("22F150", reply)]), "engine", false).unwrap();
        assert!(!found.identifiers[1].ok, "{reply}");
    }
    // Six bytes fit into one frame, and a long reply is taken whole.
    for (reply, raw) in [
        ("612 F1 06 62 F1 50 11 22 33", "11 22 33"),
        (
            "612 F1 10 0E 62 F1 50 11 22\r612 F1 21 33 44 55 66 77 88\r612 F1 22 99 AA BB 00 00 00",
            "11 22 33 44 55 66 77 88 99 AA BB",
        ),
    ] {
        let found = read::identify(&bmw(), car(&[("22F150", reply)]), "engine", false).unwrap();
        assert_eq!(found.identifiers[1].raw.as_deref(), Some(raw), "{reply}");
    }
}

#[test]
fn another_unit_answering_in_between_ends_the_connection() {
    let reply = "612 F1 10 0E 62 F1 50 11 22\r640 F1 05 62 F1 50 AA BB 00\r\
                 612 F1 21 33 44 55 66 77 88\r612 F1 22 99 AA BB 00 00 00";
    let (car, log) = logged(&[("22F150", reply)]);
    let found = read::identify(&bmw(), car, "engine", false).unwrap();
    assert!(!found.identifiers[1].ok);
    assert_eq!(requests(&log), ["22F101", "22F150"]);
}

#[test]
fn response_pending_is_waited_for_and_never_overtaken() {
    let done = "612 F1 03 7F 22 78 00 00 00\r612 F1 05 62 F1 50 11 22 00";
    let found = read::identify(&bmw(), car(&[("22F150", done)]), "engine", false).unwrap();
    assert_eq!(found.identifiers[1].raw.as_deref(), Some("11 22"));
    // The made-up body unit says "please wait" by itself before its long reply.
    let found = read::identify(&bmw(), car(&[]), "body", false).unwrap();
    assert!(found.identifiers[0].ok, "{:?}", found.identifiers[0].reason);

    // "Please wait" and then nothing: the unit is still busy, so nothing more is sent.
    let silent = "612 F1 03 7F 22 78 00 00 00\rNO DATA";
    let (car, log) = logged(&[("22F150", silent)]);
    let found = read::identify(&bmw(), car, "engine", false).unwrap();
    assert!(!found.identifiers[1].ok);
    assert_eq!(requests(&log), ["22F101", "22F150"]);
}

#[test]
fn a_refusal_and_silence_are_said_as_they_are() {
    let refused = "612 F1 03 7F 22 31 00 00 00";
    let found = read::identify(&bmw(), car(&[("22F150", refused)]), "engine", false).unwrap();
    let reason = found.identifiers[1].reason.as_deref().unwrap();
    assert!(reason.contains("refused"), "{reason}");
    assert!(found.identifiers[2].ok);

    let silent = [
        ("22F101", "NO DATA"),
        ("22F150", "NO DATA"),
        ("22F18C", "NO DATA"),
    ];
    let error = read::identify(&bmw(), car(&silent), "engine", false)
        .err()
        .unwrap();
    assert!(error.contains("did not answer"), "{error}");

    // A safety unit is not asked for another session, whatever it says.
    let (car, log) = logged(&[("190209", "629 F1 03 7F 19 7F 00 00 00")]);
    assert!(read::module_faults(&bmw(), car, "dsc").is_err());
    assert_eq!(times(&log, "1003"), 0);
}

/// A cheap copy of an adapter can accept the address command and leave the address out all the
/// same. The unit then hears nothing that is meant for it.
#[test]
fn a_silent_unit_names_the_adapter_as_one_cause() {
    let silent = [
        ("22F101", "NO DATA"),
        ("22F150", "NO DATA"),
        ("22F18C", "NO DATA"),
    ];
    let said = |id: &str, module: &str, silent: &[(&str, &str)]| {
        read::identify(&config(id, None), vehicle(silent), module, false)
            .err()
            .unwrap()
    };
    let error = said("bmw-fg", "engine", &silent);
    for part in [
        "address command",
        "without using it",
        "standard fault codes",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    // A unit that is asked without an address byte has no such cause.
    let other = said(
        "psa-aee2010",
        "bsi",
        &[("22F080", "NO DATA"), ("22F18C", "NO DATA")],
    );
    assert!(!other.contains("address command"), "{other}");
}

// ---- standard OBD in between ---------------------------------------------------------

#[test]
fn standard_obd_in_between_switches_the_address_off_and_on_again() {
    let config = bmw();
    let module = config.profile.module("engine").unwrap();
    for reply in [None, Some("NO DATA")] {
        let mut car = car(&[]);
        if let Some(reply) = reply {
            car.answer("010C", reply);
        }
        let log = car.log();
        let mut session = Session::open(&config, car, module).unwrap();
        // The simulated car answers a standard question only with the address off.
        let value = session.engine_value(0x0C);
        assert_eq!(value.is_ok(), reply.is_none(), "{value:?}");
        assert_eq!(
            sent_after(&log, "ATFCSM 1")
                .into_iter()
                .skip_while(|line| line != "ATCEA")
                .collect::<Vec<_>>(),
            [
                "ATCEA",
                "ATSH 7DF",
                "ATCRA 7E8",
                "010C",
                "ATSH 6F1",
                "ATCRA 612",
                "ATCEA 12"
            ]
        );
        assert!(session.read(0xF150).data.is_ok());
    }
}

/// Fails to send the line it is told about, from its `from`th time on.
struct Breaks {
    car: Box<Simulator>,
    line: &'static str,
    from: usize,
}

impl Transport for Breaks {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        if line.text() == self.line {
            self.from = self.from.saturating_sub(1);
            if self.from == 0 {
                return Err(io::Error::other("gone"));
            }
        }
        self.car.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.car.receive(timeout)
    }
    fn source(&self) -> Source {
        Source::Simulator
    }
}

#[test]
fn nothing_more_is_sent_when_switching_is_uncertain() {
    let config = bmw();
    let module = config.profile.module("engine").unwrap();
    // switching off, and switching on again after the question
    for (line, from, asked) in [("ATCEA", 1, false), ("ATCEA 12", 2, true)] {
        let car = car(&[]);
        let log = car.log();
        let broken = Box::new(Breaks { car, line, from });
        let mut session = Session::open(&config, broken, module).unwrap();
        assert!(session.engine_value(0x0C).is_err(), "{line}");
        assert_eq!(times(&log, "010C"), usize::from(asked), "{line}");
        let before = log.lock().unwrap().len();
        let after = session.read(0xF150).data;
        assert!(after.is_err(), "{line}");
        assert_eq!(log.lock().unwrap().len(), before, "{line}");
    }
}

/// When the adapter does not confirm that the address is off again, that is said, also for a unit
/// that never answered.
#[test]
fn an_address_that_may_still_be_on_is_said() {
    let broken = |car| {
        Box::new(Breaks {
            car,
            line: "ATCEA",
            from: 1,
        })
    };
    let found = read::identify(&bmw(), broken(car(&[])), "engine", false).unwrap();
    assert!(!found.complete);
    let said = |text: &str| text.contains("unit's address");
    assert!(
        found.notes.iter().any(|note| said(note)),
        "{:?}",
        found.notes
    );

    let silent = [
        ("22F101", "NO DATA"),
        ("22F150", "NO DATA"),
        ("22F18C", "NO DATA"),
    ];
    let error = read::identify(&bmw(), broken(car(&silent)), "engine", false)
        .err()
        .unwrap();
    assert!(said(&error), "{error}");
}

// ---- recording -----------------------------------------------------------------------

#[test]
fn a_recording_hides_the_vehicle_and_serial_number_of_these_units() {
    let config = bmw();
    let file = scratch("bmw-talk").join("talk.txt");
    let recording = Recording::create(&file, &config).unwrap();
    let module = config.profile.module("engine").unwrap();
    let mut session = Session::open(&config, recording.wrap(vehicle(&[])), module).unwrap();
    for did in [0xF101, 0xF150, 0xF18C, 0xF190] {
        let data = session.read(did).data.unwrap();
        assert!(did != 0xF190 || data == VIN);
    }
    drop(session);
    recording.finish().unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert_hidden(&text, VIN);
    assert_hidden(&text, SERIAL);
    // The shape stays: who sent it, the address byte, the length and what it answers.
    assert!(text.contains("< 612 F1 10 14 62 F1 90 xx xx\\r"), "{text}");
    assert!(text.contains("< 612 F1 21 xx xx xx xx xx xx\\r"), "{text}");

    // Nor does a vehicle number get in as the answer to another request, or without the address byte.
    let elsewhere = "612 F1 10 14 62 F1 50 54 45\r612 F1 21 53 54 30 30 30 30\r\
                     612 F1 22 30 30 30 30 30 30\r612 F1 23 30 30 31 00 00 00";
    let stripped = "612 10 14 62 F1 90 54 45 53\r612 21 54 30 30 30 30 30 30";
    // On one frame only, without a space, and late, while the address is switched off.
    let in_part =
        "612 F1 10 14 62 F1 90 54 45\r612 21 53 54 30 30 30 30 30\r612 F1 22 30 30 30 30 30 30";
    let joined = "612F1 10 14 62 F1 90 54 45 53\r612F121 53 54 30 30 30 30";
    let late = "OK\r\r>612 F1 10 14 62 F1 90 54 45\r612 F1 21 53 54 30 30 30 30\r\
                612 F1 22 30 30 30 30 30 30\r612 F1 23 30 30 31 00 00 00";
    for (command, reply) in [
        ("22F150", elsewhere),
        ("22F150", stripped),
        ("22F150", in_part),
        ("22F150", joined),
        ("ATCEA", late),
    ] {
        std::fs::remove_file(&file).unwrap();
        let recording = Recording::create(&file, &config).unwrap();
        let car = recording.wrap(vehicle(&[(command, reply)]));
        let _ = read::identify(&config, car, "engine", false);
        recording.finish().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("> 22F150\n"), "{text}");
        assert_hidden(&text, VIN);
    }
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

// ---- every command that opens a unit -------------------------------------------------

#[test]
fn the_commands_that_open_a_unit_work_with_it() {
    let desk = Desk::new("bmw-cli");
    let run = |args: &[&str]| {
        let args = [&["--profile", "bmw-fg"], args].concat();
        let output = desk.run(&args);
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(0), "{args:?}: {error}{printed}");
        printed
    };
    let listed = run(&["profiles"]);
    assert!(listed.contains("6F1/612, address byte 12"), "{listed}");
    assert!(run(&["identify", "engine"]).contains("F101"));
    assert!(run(&["dtc", "--module", "engine"]).contains("engine"));
    let report = run(&[
        "report",
        "--car",
        "BMW",
        "--year",
        "2016",
        "--adapter",
        "x",
        "--module",
        "engine",
    ]);
    assert!(report.contains("module engine fault codes"), "{report}");
    let printed = run(&["full-read", "--out", "full.json", "--module", "engine"]);
    assert_hidden(&printed, VIN);
    assert_hidden(&printed, SERIAL);
    let file = std::fs::read_to_string(desk.0.join("full.json")).unwrap();
    let full: serde_json::Value = serde_json::from_str(&file).unwrap();
    let module = &full["modules"][0];
    assert_eq!(module["identification"]["state"], "whole", "{module}");
    assert_eq!(module["faults"]["state"], "whole", "{module}");
}

#[test]
fn a_real_car_is_told_about_the_alarm() {
    let faults = read::module_faults(&bmw(), Box::new(Vehicle(car(&[]))), "engine").unwrap();
    assert!(
        faults
            .notes
            .iter()
            .any(|note| note.contains("locked car") && note.contains("alarm")),
        "{:?}",
        faults.notes
    );
}
