//! What a reading may claim: the whole car, a module's session, the choice of
//! definitions, and when to stop asking.

mod common;

use argamak::car::Config;
use argamak::link::sim::Simulator;
use argamak::read;
use common::{car, config, fixtures, psa, scratch, times, vehicle, with_session};

fn read_all(config: &Config, car: Box<Simulator>, module: &str) -> Result<read::Zones, String> {
    common::read_zones(config, car, module, None)
}

fn zone<'a>(zones: &'a read::Zones, id: &str) -> &'a read::ZoneReading {
    zones.zones.iter().find(|z| z.zone == id).unwrap()
}

fn says_engine(text: &str) -> bool {
    text.contains("7E8") && text.contains("engine")
}

// ---- the engine unit ----------------------------------------------------------

/// Only the gearbox is heard; it has no code and offers the engine speed.
const GEARBOX_ONLY: [(&str, &str); 5] = [
    ("0100", "7E9 06 41 00 00 10 00 00 00"),
    ("03", "7E9 02 43 00 00 00 00 00 00"),
    ("07", "7E9 02 47 00 00 00 00 00 00"),
    ("0A", "7E9 02 4A 00 00 00 00 00 00"),
    ("010C", "7E9 04 41 0C 1A F8 00 00 00"),
];

#[test]
fn a_gearbox_answering_alone_is_not_the_car() {
    let faults = read::faults(&psa(), car(&GEARBOX_ONLY)).unwrap();
    for list in [&faults.stored, &faults.pending, &faults.permanent] {
        assert!(!list.ok && list.codes.is_none(), "{:?}", list.reason);
        assert!(list.reason.as_ref().unwrap().contains("7E8"));
    }
    assert!(
        faults.notes.iter().any(|n| says_engine(n)),
        "{:?}",
        faults.notes
    );

    let status = read::status(&psa(), car(&GEARBOX_ONLY)).unwrap();
    assert!(!status.car_answers);
    assert!(says_engine(status.car_reason.as_ref().unwrap()));
    assert_eq!(status.control_units, ["7E9"]);

    let names = ["rpm".to_owned()];
    let live = read::live(&psa(), car(&GEARBOX_ONLY), &names, 1).unwrap();
    assert!(
        live.notes.iter().any(|n| says_engine(n)),
        "{:?}",
        live.notes
    );
}

#[test]
fn a_value_the_engine_offers_but_does_not_give_is_said_to_be_from_another_unit() {
    let both = [
        (
            "0100",
            "7E8 06 41 00 00 10 00 00 00\r7E9 06 41 00 00 10 00 00 00",
        ),
        ("010C", "7E9 04 41 0C 1A F8 00 00 00"),
    ];
    let names = ["rpm".to_owned()];
    let live = read::live(&psa(), car(&both), &names, 2).unwrap();
    assert_eq!(live.readings[0].control_unit.as_deref(), Some("7E9"));
    assert!(
        live.notes.iter().any(|n| says_engine(n)),
        "{:?}",
        live.notes
    );
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The list of the engine unit was cut, refused or put off. That of the gearbox is whole.
#[test]
fn a_value_is_not_called_unsupported_while_a_list_is_missing() {
    for engine in [
        "7E8 06 41 00 BE 3E",
        "7E8 03 7F 01 22 00 00 00 00",
        "7E8 03 7F 01 21 00 00 00 00",
    ] {
        let first = format!("{engine}\r7E9 06 41 00 80 00 00 00 00");
        let live = read::live(&psa(), car(&[("0100", &first)]), &names(&["rpm"]), 1).unwrap();
        let rpm = &live.readings[0];
        assert_eq!(rpm.state, "error", "{engine}");
        let reason = rpm.reason.as_deref().unwrap();
        assert!(
            reason.contains("cannot tell") && reason.contains("7E8"),
            "{reason}"
        );
        assert!(live.notes.iter().any(|n| n.contains("7E8")), "{engine}");
    }
    // An engine unit that is silent may offer it just as well.
    let coolant = names(&["coolant_temp"]);
    let live = read::live(&psa(), car(&GEARBOX_ONLY), &coolant, 1).unwrap();
    assert_eq!(live.readings[0].state, "error");
}

#[test]
fn a_silent_gearbox_does_not_take_away_what_the_engine_unit_offers() {
    // 7E9 says that it has more to list, and then does not list it.
    let both = "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 01 00";
    let voltage = names(&["control_module_voltage"]);
    let live = read::live(&psa(), car(&[("0100", both)]), &voltage, 1).unwrap();
    assert_eq!(live.readings[0].control_unit.as_deref(), Some("7E8"));
    assert_eq!(live.readings[0].count, 1);
}

#[test]
fn a_value_that_was_never_asked_for_is_not_blamed_on_the_engine_unit() {
    let stop = Some(stop_after(0));
    let live = read::live_until(&psa(), car(&[]), &names(&["rpm"]), 1, stop).unwrap();
    assert!(
        !live.notes.iter().any(|n| n.contains("gave no value")),
        "{:?}",
        live.notes
    );
}

#[test]
fn the_first_cause_of_a_lost_connection_ends_the_sampling_and_is_named() {
    let mut car = car(&[("010C", "STOPPED")]);
    car.answer_first("010C", "7E8 04 41 0C 1A F8 00 00 00");
    let log = car.log();
    let live = read::live(&psa(), car, &names(&["rpm", "coolant_temp"]), 3).unwrap();
    assert_eq!(times(&log, "010C") + times(&log, "0105"), 3);
    let ended = live.notes.iter().find(|n| n.contains("ended early"));
    assert!(ended.is_some_and(|n| n.contains("STOPPED")), "{ended:?}");
    for reading in &live.readings {
        let reason = reading.reason.as_deref().unwrap();
        assert!(reason.contains("STOPPED"), "{reason}");
    }
}

// ---- what status says -----------------------------------------------------------

#[test]
fn a_unit_that_answered_once_and_then_not_is_not_forgotten() {
    // Neither unit fills its frames, so the question is asked again to be sure.
    let mut car = car(&[("0100", "7E9 06 41 00 80 00 00 01")]);
    car.answer_first("0100", "7E8 06 41 00 BE 3E B8 10\r7E9 06 41 00 80 00 00 01");
    let status = read::status(&psa(), car).unwrap();
    assert_eq!(status.control_units, ["7E8", "7E9"]);
    assert!(!status.car_answers);
    assert!(status.car_reason.unwrap().contains("7E8"));
}

#[test]
fn an_adapter_that_cannot_measure_the_voltage_can_still_ask_the_car() {
    let status = read::status(&psa(), car(&[("ATRV", "?")])).unwrap();
    assert!(status.voltage.is_none() && status.car_answers);
}

#[test]
fn the_car_is_blamed_only_for_its_silence() {
    let reason = |misbehave: &[(&str, &str)]| {
        let status = read::status(&psa(), vehicle(misbehave)).unwrap();
        status.car_reason.unwrap()
    };
    let unreadable = reason(&[("0100", "7E8 06 41 00 BE 3E B8 1")]);
    assert!(unreadable.contains("unreadable"), "{unreadable}");
    let not_asked = reason(&[("ATRV", "STOPPED")]);
    assert!(
        not_asked.contains("not asked") && not_asked.contains("STOPPED"),
        "{not_asked}"
    );
    for reason in [unreadable, not_asked] {
        assert!(!reason.contains("ignition"), "{reason}");
        assert!(!reason.contains("did not answer"), "{reason}");
    }
}

// ---- a car that stops answering ----------------------------------------------

#[test]
fn live_stops_asking_a_car_that_stopped_answering() {
    let silent = car(&[("010C", "NO DATA"), ("0105", "NO DATA")]);
    let log = silent.log();
    let names = ["rpm".to_owned(), "coolant_temp".to_owned()];
    let live = read::live(&psa(), silent, &names, 100).unwrap();
    assert_eq!(times(&log, "010C") + times(&log, "0105"), 5);
    for reading in &live.readings {
        assert_eq!((reading.count, reading.failed), (0, 100));
        let reason = reading.reason.as_ref().unwrap();
        assert!(reason.contains("stopped answering"), "{reason}");
    }
}

#[test]
fn one_silent_value_does_not_stop_the_others() {
    let names = ["rpm".to_owned(), "coolant_temp".to_owned()];
    let live = read::live(&psa(), car(&[("010C", "NO DATA")]), &names, 20).unwrap();
    assert_eq!(live.readings[1].count, 20);
}

// ---- sessions ----------------------------------------------------------------

const LEFT_SESSION: &str = "652 03 7F 22 7F 00 00 00 00";

#[test]
fn a_module_that_fell_back_to_the_default_session_is_reopened() {
    let mut fallen = Box::new(Simulator::new());
    fallen.answer_first("22B002", LEFT_SESSION);
    let log = fallen.log();
    let zones = read_all(&with_session(psa(), "bsi"), fallen, "bsi").unwrap();
    assert!(zone(&zones, "B002").ok, "{:?}", zone(&zones, "B002").reason);
    assert_eq!(times(&log, "1003"), 2);
    assert!(
        zones
            .notes
            .iter()
            .any(|n| n.contains("left the extended session"))
    );
}

#[test]
fn a_module_that_keeps_falling_back_is_not_reopened_forever() {
    let after = ["22B002", "22B003", "22F18C", "22F190"];
    let stubborn = after.map(|command| (command, LEFT_SESSION));
    let stubborn = car(&stubborn);
    let log = stubborn.log();
    let zones = read_all(&with_session(psa(), "bsi"), stubborn, "bsi").unwrap();
    assert!(!zone(&zones, "F190").ok);
    assert_eq!(times(&log, "1003"), 3);
}

#[test]
fn a_refusal_after_silence_is_asked_again_before_it_is_believed() {
    // B004 never answers; its late "not available" lands in the next window.
    let mut late = Box::new(Simulator::new());
    late.answer_first("22F18C", "652 03 7F 22 31 00 00 00 00");
    let log = late.log();
    let zones = read_all(&psa(), late, "bsi").unwrap();
    assert!(zone(&zones, "F18C").ok, "{:?}", zone(&zones, "F18C").reason);
    assert_eq!(times(&log, "22F18C"), 2);
}

#[test]
fn a_safety_module_gets_no_extended_session() {
    for (module, unit) in [("abs", "68D"), ("airbag", "644"), ("steering", "695")] {
        let refusal = format!("{unit} 03 7F 19 7F");
        let refusing = car(&[("190209", &refusal)]);
        let log = refusing.log();
        let error = read::module_faults(&psa(), refusing, module).err().unwrap();
        assert!(error.contains("0x7F"), "{error}");
        assert_eq!(times(&log, "1003"), 0, "{module}");
    }
}

// ---- which definitions --------------------------------------------------------

/// F080 of the body computer: a part number in bytes 1 to 5.
const UNKNOWN_BODY: &str = "652 10 09 62 F0 80 11 11 11\r652 21 11 11 11 00 00 00 00";

#[test]
fn the_body_computer_is_identified_before_it_is_decoded() {
    let known = car(&[]);
    let log = known.log();
    let zones = read_all(&psa(), known, "bsi").unwrap();
    assert_eq!(zones.definitions.chosen_by, "identification");
    assert_eq!(zones.definitions.variant.as_deref(), Some("BSI2010_EV"));
    assert!(times(&log, "22F080") == 1);

    let unknown = car(&[("22F080", UNKNOWN_BODY)]);
    let log = unknown.log();
    let error = read_all(&psa(), unknown, "bsi").err().unwrap();
    assert!(error.contains("BSI2010, BSI2010_EV"), "{error}");
    assert_eq!(times(&log, "22A001"), 0);

    let named = config("psa-aee2010", Some("bsi2010"));
    let zones = read_all(&named, car(&[("22F080", UNKNOWN_BODY)]), "bsi").unwrap();
    assert_eq!(zones.definitions.chosen_by, "person");
    // Naming the body computer's kind does not stop the multimedia unit.
    let zones = read_all(&named, car(&[]), "ivi").unwrap();
    assert_eq!(zones.definitions.chosen_by, "identification");
}

#[test]
fn a_broken_definition_file_blocks_only_the_unit_that_needs_it() {
    let dir = scratch("broken");
    for name in ["RCC.json", "IVI.json"] {
        std::fs::copy(fixtures().join(name), dir.join(name)).unwrap();
    }
    std::fs::write(dir.join("NAC.json"), "{").unwrap();
    let mut broken = psa();
    broken.zones_dir = Some(dir.clone());
    let zones = read_all(&broken, car(&[]), "ivi").unwrap();
    assert_eq!(zones.definitions.file, "RCC.json");
    assert!(
        zones.notes.iter().any(|n| n.contains("NAC.json")),
        "{:?}",
        zones.notes
    );

    broken.definitions = Some("NAC".into());
    let error = read_all(&broken, car(&[]), "ivi").err().unwrap();
    assert!(error.contains("NAC.json"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn definition_errors_name_the_file_but_not_where_it_is() {
    let dir = scratch("private-place");
    let mut hidden = psa();
    hidden.zones_dir = Some(dir.clone());
    let check = |config: &Config| {
        let error = read_all(config, car(&[]), "ivi").err().unwrap();
        assert!(!error.contains("private-place"), "{error}");
        assert!(error.contains(".json"), "{error}");
    };
    check(&hidden);
    for name in ["RCC.json", "NAC.json", "IVI.json"] {
        std::fs::write(dir.join(name), "{").unwrap();
    }
    check(&hidden);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn decoded_values_of_an_unverified_profile_say_so() {
    let zones = read_all(&psa(), car(&[]), "ivi").unwrap();
    assert!(
        zones.notes.iter().any(|n| n.contains("unverified")),
        "{:?}",
        zones.notes
    );
}

#[test]
fn a_zone_that_only_a_broken_file_may_define_is_not_called_undefined() {
    let dir = scratch("broken-zone");
    for name in ["RCC.json", "IVI.json"] {
        std::fs::copy(fixtures().join(name), dir.join(name)).unwrap();
    }
    std::fs::write(dir.join("NAC.json"), "{").unwrap();
    let mut broken = psa();
    broken.zones_dir = Some(dir.clone());
    assert!(read::plan_zones(&broken, "ivi", Some("ABCD")).is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_broken_included_file_is_named() {
    let dir = scratch("broken-include");
    let main = r#"{"tx_id": "752", "rx_id": "652", "include_zone_object": "Gone",
        "zones": {}}"#;
    std::fs::write(dir.join("BSI2010.json"), main).unwrap();
    std::fs::write(dir.join("Gone"), [0xFF]).unwrap();
    let mut broken = psa();
    broken.zones_dir = Some(dir.clone());
    let error = read::plan_zones(&broken, "bsi", None).err().unwrap();
    assert!(error.contains("Gone cannot be read"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_change_decoded_under_an_unverified_profile_says_so() {
    let dir = scratch("diff-note");
    let save = |name: &str, misbehave: &[(&str, &str)]| {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).unwrap();
        read::save_backup(&psa(), car(misbehave), "ivi", &dir)
            .unwrap()
            .file
    };
    let first = save("a", &[]);
    let second = save("b", &[("22A001", "664 04 62 A0 01 02 00 00 00")]);
    let diff = read::diff(&first, &second, Some(&fixtures())).unwrap();
    assert!(
        diff.notes.iter().any(|n| n.contains("unverified")),
        "{:?}",
        diff.notes
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// ---- a read that is ended early -----------------------------------------------

/// Gives a reason from the `after`th time it is asked.
fn stop_after(after: u32) -> read::Stop {
    let asked = std::cell::Cell::new(0);
    Box::new(move || {
        asked.set(asked.get() + 1);
        (asked.get() > after).then_some("enough")
    })
}

#[test]
fn a_stopped_zone_read_gives_what_it_has_and_leaves_the_session() {
    let config = with_session(psa(), "bsi");
    let limit = read::Limit {
        stop: Some(stop_after(7)),
        ..read::Limit::default()
    };
    let plan = read::plan_zones(&config, "bsi", None)
        .unwrap()
        .limited(limit);
    let stopped = car(&[]);
    let log = stopped.log();
    let zones = read::read_zones(&config, stopped, plan, false).unwrap();
    assert!(!zones.complete);
    assert_eq!(zones.zones.len(), 7);
    assert_eq!(zones.next_zone.as_deref(), Some("B003"));
    assert!(zones.notes.iter().any(|n| n.starts_with("enough")));
    let log = log.lock().unwrap();
    assert_eq!(log.last().map(String::as_str), Some("1001"), "{log:?}");
}

#[test]
fn a_stopped_live_read_keeps_its_readings() {
    let names = ["rpm".to_owned()];
    let stop = Some(stop_after(3));
    let live = read::live_until(&psa(), car(&[]), &names, 10, stop).unwrap();
    let rpm = &live.readings[0];
    assert_eq!((rpm.count, rpm.failed), (3, 7));
    assert_eq!(rpm.reason.as_deref(), Some("enough"));
    assert!(live.notes.iter().any(|n| n.contains("ended early")));
}

// ---- hints on a real car ------------------------------------------------------

#[test]
fn the_cable_hint_covers_newer_cars_too() {
    let silent = vehicle(&[("22F080", "NO DATA"), ("22A001", "NO DATA")]);
    let plan_of = psa();
    let plan = read::plan_zones(&plan_of, "bsi", Some("A001")).unwrap();
    let error = read::read_zones(&plan_of, silent, plan, false)
        .err()
        .unwrap();
    for part in ["3/8", "6/14", "without"] {
        assert!(error.contains(part), "{part}: {error}");
    }
}

#[test]
fn a_silent_volvo_is_told_about_29_bit_not_the_ignition_alone() {
    let volvo = config("volvo-spa", None);
    let error = read::faults(&volvo, vehicle(&[("0100", "NO DATA")]))
        .err()
        .unwrap();
    assert!(
        error.contains("29-bit") && error.contains("2022"),
        "{error}"
    );
    assert!(!error.contains("or the ignition is off"), "{error}");
    assert!(!error.contains("Possible causes"), "{error}");
}

// ---- reasons that must not get lost --------------------------------------------------

#[test]
fn a_value_that_was_never_asked_for_keeps_its_own_reason() {
    let faulty = [("0140", "7E8 06 41 40 40 00"), ("010C", "NO DATA")];
    let names = names(&["rpm", "control_module_voltage"]);
    let live = read::live(&psa(), car(&faulty), &names, 9).unwrap();
    let [rpm, voltage] = &live.readings[..] else {
        panic!("two readings");
    };
    let reason = |one: &read::Reading| one.reason.clone().unwrap();
    assert!(reason(rpm).contains("stopped answering"), "{}", reason(rpm));
    let why = reason(voltage);
    assert!(why.contains("cannot tell whether it is supported"), "{why}");
    // and what was wrong with the list, not only that there is none
    assert!(why.contains("cut off"), "{why}");
}

#[test]
fn a_place_that_cannot_be_read_is_named_when_a_definition_file_is_missing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("closed-zones");
    let closed = dir.join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o000)).unwrap();
    let config = Config {
        zones_dir: Some(dir.clone()),
        ..psa()
    };
    let error = read::plan_zones(&config, "bsi", None).err().unwrap();
    std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o700)).unwrap();
    assert!(
        error.contains("not found") && error.contains("could not be read"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A car behind a program that breaks at one command.
struct Breaking(Box<Simulator>, &'static str);

impl argamak::link::Transport for Breaking {
    fn send(&mut self, line: &argamak::link::Line) -> std::io::Result<()> {
        self.0.send(line)?;
        assert_ne!(line.text(), self.1, "a mistake in the program");
        Ok(())
    }
    fn receive(&mut self, timeout: std::time::Duration) -> std::io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> argamak::common::Source {
        self.0.source()
    }
}

#[test]
fn nothing_more_is_sent_after_a_mistake_in_the_program() {
    // The second zone after the extended session was opened.
    let car = car(&[]);
    let log = car.log();
    let car = Box::new(Breaking(car, "22B002"));
    let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        common::read_zones(&with_session(psa(), "bsi"), car, "bsi", None)
    }));
    assert!(broken.is_err());
    assert_eq!(times(&log, "1003"), 1);
    assert_eq!(log.lock().unwrap().last().unwrap(), "22B002");
}

// ---- silence after an answer ----------------------------------------------------------

/// Seen with this kind of adapter on a real car: 03 and 07 are answered and 0A is not.
#[test]
fn a_car_without_permanent_codes_is_not_told_to_check_its_ignition() {
    let faults = read::faults(&psa(), vehicle(&[("0A", "NO DATA")])).unwrap();
    assert!(faults.stored.ok && faults.pending.ok);
    assert!(!faults.permanent.ok && faults.permanent.codes.is_none());
    let reason = faults.permanent.reason.unwrap();
    assert!(reason.contains("many cars do not"), "{reason}");
    for wrong in ["ignition", "seated", "wiring", "cable"] {
        assert!(!reason.contains(wrong), "{reason}");
    }
    // The same for the other lists and values: the car did answer the first question.
    let faults = read::faults(&psa(), vehicle(&[("07", "NO DATA")])).unwrap();
    let reason = faults.pending.reason.unwrap();
    assert!(
        reason.contains("NO DATA") && !reason.contains("ignition"),
        "{reason}"
    );
    let live = read::live(&psa(), vehicle(&[("010C", "NO DATA")]), &names(&["rpm"]), 1).unwrap();
    let reason = live.readings[0].reason.as_deref().unwrap();
    assert!(!reason.contains("ignition"), "{reason}");
}

#[test]
fn a_silent_zone_of_a_module_that_answers_is_not_blamed_on_the_wiring() {
    let zones = common::read_zones(&psa(), vehicle(&[]), "bsi", None).unwrap();
    let reason = zone(&zones, "B004").reason.as_deref().unwrap();
    assert!(
        !reason.contains("ignition") && !reason.contains("cable"),
        "{reason}"
    );
    // A module that never answers still gets the likely reasons.
    let silent = common::read_zones(
        &psa(),
        vehicle(&[("22A001", "NO DATA")]),
        "bsi",
        Some("A001"),
    );
    let named = config("psa-aee2010", Some("BSI2010_EV"));
    assert!(silent.is_ok(), "it was identified before");
    let mute = [("22A001", "NO DATA"), ("22F080", "NO DATA")];
    let error = common::read_zones(&named, vehicle(&mute), "bsi", Some("A001"))
        .err()
        .unwrap();
    assert!(error.contains("ignition"), "{error}");
}
