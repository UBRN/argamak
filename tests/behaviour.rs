//! The core against a simulator that is told to misbehave.

use argamak::backup;
use argamak::elm::{Elm, ElmError};
use argamak::guard::Request;
use argamak::ops::{self, CodeList, Config, Source, Zones};
use argamak::profile;
use argamak::sim::Simulator;
use argamak::transport::{Command, Transport};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zones")
}

fn config(port: Option<&str>) -> Config {
    Config {
        port: port.map(str::to_owned),
        ble: None,
        profile: profile::load("psa-aee2010").unwrap(),
        zones_dir: Some(fixtures()),
        definitions: None,
    }
}

fn car(misbehave: &[(&str, &str)]) -> Simulator {
    let mut car = Simulator::new();
    for (command, reply) in misbehave {
        car.answer(command, reply);
    }
    car
}

fn sim(misbehave: &[(&str, &str)]) -> Box<Simulator> {
    Box::new(car(misbehave))
}

/// The simulator posing as a serial port, to see what a real car's results say.
struct Vehicle(Simulator);

impl Transport for Vehicle {
    fn send(&mut self, command: &Command) -> io::Result<()> {
        self.0.send(command)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        Source::Vehicle
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("argamak-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_zones(
    config: &Config,
    car: Box<dyn Transport>,
    zone: Option<&str>,
    show_identity: bool,
) -> Result<Zones, String> {
    let plan = ops::plan_zones(config, "bsi", zone)?;
    ops::read_zones(config, car, plan, show_identity)
}

fn one_zone(misbehave: &[(&str, &str)], zone: &str) -> Result<Zones, String> {
    read_zones(&config(None), sim(misbehave), Some(zone), false)
}

/// What was written after `command`.
fn sent_after(log: &std::sync::Mutex<Vec<String>>, command: &str) -> Vec<String> {
    let log = log.lock().unwrap();
    let at = log.iter().position(|c| c == command).expect("command sent");
    log[at + 1..].to_vec()
}

fn stored(misbehave: &[(&str, &str)]) -> CodeList {
    ops::faults(&config(None), sim(misbehave)).unwrap().stored
}

const TWO_UNITS: (&str, &str) = (
    "0100",
    "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 00 00",
);

// ---- "no codes" ---------------------------------------------------------------------

#[test]
fn no_codes_needs_every_unit_that_answered_the_first_request() {
    let list = stored(&[TWO_UNITS, ("03", "7E8 02 43 00 00 00 00 00 00")]);
    assert!(!list.ok && list.codes.is_none());
    assert_eq!(
        list.reason.as_deref(),
        Some("control unit 7E9 did not answer")
    );

    let both = stored(&[
        TWO_UNITS,
        (
            "03",
            "7E8 02 43 00 00 00 00 00 00\r7E9 02 43 00 00 00 00 00 00",
        ),
    ]);
    assert!(both.ok);
    assert_eq!(both.codes, Some(vec![]));
}

#[test]
fn an_incomplete_list_keeps_the_codes_it_has() {
    let list = stored(&[
        TWO_UNITS,
        (
            "03",
            "7E8 04 43 01 01 71 00 00 00\r7E9 03 7F 03 11 00 00 00 00",
        ),
    ]);
    assert!(!list.ok);
    assert_eq!(list.codes, Some(vec!["P0171".into()]));
    assert!(list.reason.unwrap().contains("7E9"));
}

#[test]
fn a_damaged_fault_reply_is_never_no_codes() {
    for reply in [
        "7E8 02 43 00 00 00 00 00 00\r7E9 03 7F 03 78 00 00 00 00", // still pending
        "7E8 10 02 43 00 01 71 03 00", // long reply with a short length
        "7E8 04 43 00 00 55 00 00 00", // more bytes than the count
        "7E8 04 43 02 01 71 00 00 00", // fewer bytes than the count
        "7E8 08 43 00 00 00 00 00 00", // single frame longer than 7
        "7E8 10 08 43 03 01 71 03 00", // second frame missing
        "43 00",                       // headers missing
        "NO DATA",
    ] {
        let list = stored(&[("03", reply)]);
        assert!(!list.ok && list.codes.is_none(), "{reply:?}");
    }
}

#[test]
fn interleaved_long_replies_of_two_units_decode() {
    let reply = "7E8 10 08 43 03 01 71 03 00\r7E9 10 08 43 03 04 20 01 43\r\
                 7E8 21 04 20 00 00 00 00 00\r7E9 21 03 00 00 00 00 00 00";
    let list = stored(&[TWO_UNITS, ("03", reply)]);
    assert!(list.ok, "{:?}", list.reason);
    assert_eq!(list.codes.unwrap(), ["P0171", "P0300", "P0420", "P0143"]);
}

// ---- a broken connection ------------------------------------------------------------

#[test]
fn nothing_is_sent_after_the_adapter_loses_its_state() {
    for broken in ["LV RESET", "ERR94", "ACT ALERT", "ELM327 v1.5", "STOPPED"] {
        let car = car(&[("22A001", broken)]);
        let log = car.log();
        let zones = read_zones(&config(None), Box::new(car), None, false);
        assert!(zones.is_ok_and(|z| !z.complete) || !broken.is_empty());
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{broken}");
    }
}

#[test]
fn nothing_is_sent_after_a_reset_in_the_extended_session() {
    let car = car(&[("22B002", "LV RESET")]);
    let log = car.log();
    let zones = read_zones(&config(None), Box::new(car), None, false).unwrap();
    // not even the request that closes the session
    assert_eq!(sent_after(&log, "22B002"), [""; 0]);
    assert!(zones.notes.iter().any(|n| n.contains("not confirmed")));
}

#[test]
fn nothing_is_sent_after_a_failed_write() {
    let mut car = Simulator::new();
    car.break_write("03");
    let log = car.log();
    let faults = ops::faults(&config(None), Box::new(car)).unwrap();
    assert!(!faults.stored.ok && !faults.pending.ok && !faults.permanent.ok);
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

#[test]
fn nothing_is_sent_after_a_timeout() {
    let mut car = Simulator::new();
    car.hang("010C");
    let log = car.log();
    let (mut elm, _) = Elm::start(Box::new(car)).unwrap();
    assert_eq!(
        elm.request(&Request::current_data(0x0C)),
        Err(ElmError::Timeout)
    );
    assert_eq!(
        elm.request(&Request::current_data(0x05)),
        Err(ElmError::Dead)
    );
    assert_eq!(sent_after(&log, "010C"), [""; 0]);
}

// ---- response pending ----------------------------------------------------------------

#[test]
fn no_next_request_on_top_of_a_pending_one() {
    let car = car(&[("22A001", "652 03 7F 22 78")]);
    let log = car.log();
    let zones = read_zones(&config(None), Box::new(car), None, false).unwrap();
    assert_eq!(sent_after(&log, "22A001"), [""; 0]);
    assert!(!zones.complete);

    let car = self::car(&[("03", "7E8 03 7F 03 78 00 00 00 00")]);
    let log = car.log();
    let faults = ops::faults(&config(None), Box::new(car)).unwrap();
    assert!(!faults.pending.ok && !faults.permanent.ok);
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

// ---- where data comes from -------------------------------------------------------------

#[test]
fn the_source_and_the_cable_note_follow_the_transport() {
    // A port in the configuration does not turn the simulator into a vehicle.
    let labelled = config(Some("/dev/not-opened"));
    let faults = ops::faults(&labelled, sim(&[])).unwrap();
    assert_eq!(faults.source, Source::Simulator);
    assert!(faults.notes.is_empty());

    let real = ops::faults(&config(None), Box::new(Vehicle(car(&[])))).unwrap();
    assert_eq!(real.source, Source::Vehicle);
    assert!(real.notes.iter().any(|n| n.contains("3/8")));
}

#[test]
fn a_silent_module_is_an_error_and_suggests_the_cable_on_a_real_car() {
    let silent = [("22F080", "NO DATA"), ("22A001", "NO DATA")];
    let simulated = one_zone(&silent, "A001").err().unwrap();
    assert!(simulated.contains("did not answer") && !simulated.contains("cable"));
    let real = Box::new(Vehicle(car(&silent)));
    let real = read_zones(&config(None), real, Some("A001"), false)
        .err()
        .unwrap();
    assert!(real.contains("pins 3/8") && real.contains("not certain"));
}

#[test]
fn a_car_on_another_protocol_is_named_as_such() {
    for reply in ["NO DATA", "UNABLE TO CONNECT", "CAN ERROR"] {
        let outcome = ops::faults(&config(None), sim(&[("0100", reply)]));
        assert!(
            outcome.is_err_and(|e| e.contains("protocol is not supported or the ignition is off")),
            "{reply}"
        );
    }
}

// ---- adapter setup and identity of the adapter --------------------------------------------

#[test]
fn the_adapter_is_set_up_the_same_way_every_time() {
    let car = Simulator::new();
    let log = car.log();
    read_zones(&config(None), Box::new(car), Some("A001"), false).unwrap();
    let log = log.lock().unwrap();
    for command in [
        "ATD0", "ATH1", "ATSP6", "ATCAF1", "ATCFC1", "ATAT0", "ATSTFF",
    ] {
        assert!(log.iter().any(|c| c == command), "{command}: {log:?}");
    }
    assert!(!log.iter().any(|c| c == "ATSP0" || c == "ATDPN"));
}

#[test]
fn only_the_adapter_version_is_repeated() {
    let car = sim(&[("ATZ", "ELM327 v1.5 SN12345")]);
    let status = ops::status(&config(None), car).unwrap();
    assert_eq!(status.adapter, "ELM327 v1.5");
    for banner in ["hello", "ELM327 vSECRET", "ELM327 v1.5SECRET"] {
        let outcome = ops::status(&config(None), sim(&[("ATZ", banner)]));
        assert!(
            outcome.is_err_and(|e| e.contains("adapter did not answer") && !e.contains("SECRET")),
            "{banner}"
        );
    }
}

#[test]
fn an_adapter_that_refuses_a_setting_is_an_error() {
    for setting in ["ATFCSH 752", "ATH1", "ATSP6"] {
        let outcome = one_zone(&[(setting, "?")], "A001");
        assert!(outcome.is_err_and(|e| e.contains(setting)), "{setting}");
    }
}

#[test]
fn voltage_may_have_a_space_before_the_unit() {
    let status = ops::status(&config(None), sim(&[("ATRV", "12.6 V")])).unwrap();
    assert_eq!(status.voltage, Some(12.6));
}

// ---- sessions --------------------------------------------------------------------------------

#[test]
fn the_extended_session_is_opened_only_after_a_refusal() {
    for (zone, expected) in [("A001", "default"), ("B001", "extended")] {
        let car = Simulator::new();
        let log = car.log();
        let zones = read_zones(&config(None), Box::new(car), Some(zone), false).unwrap();
        assert!(zones.zones[0].ok, "{zone}");
        assert_eq!(zones.zones[0].session, Some(expected));
        let log = log.lock().unwrap();
        let asked = log.iter().any(|c| c == "1003");
        assert_eq!(asked, expected == "extended", "{log:?}");
        if asked {
            assert_eq!(log.last().map(String::as_str), Some("1001"));
        }
    }
}

#[test]
fn the_extended_session_is_opened_again_after_a_long_gap() {
    let mut car = Simulator::new();
    car.slow("22B004", Duration::from_millis(4100));
    let log = car.log();
    read_zones(&config(None), Box::new(car), None, false).unwrap();
    let log = log.lock().unwrap();
    let opened: Vec<usize> = (0..log.len()).filter(|i| log[*i] == "1003").collect();
    assert_eq!(opened.len(), 2, "{log:?}");
    assert_eq!(log[opened[1] - 1], "22B004");
}

#[test]
fn an_unconfirmed_session_change_is_reported() {
    let zones = one_zone(&[("1001", "NO DATA")], "B001").unwrap();
    assert!(zones.notes.iter().any(|n| n.contains("not confirmed")));

    // No answer to opening it: the state is unknown, so nothing else is read.
    let car = car(&[("1003", "NO DATA")]);
    let log = car.log();
    let zones = read_zones(&config(None), Box::new(car), None, false).unwrap();
    assert!(zones.notes.iter().any(|n| n.contains("not known")));
    assert_eq!(sent_after(&log, "1003"), [""; 0]);

    // A plain refusal is certain; reading goes on in the default session.
    let refused = one_zone(&[("1003", "652 03 7F 10 22")], "B001").unwrap();
    assert!(refused.notes.iter().any(|n| n.contains("not opened")));
    assert_eq!(refused.zones[0].session, Some("default"));
}

// ---- modules and zones -------------------------------------------------------------------------

#[test]
fn a_damaged_zone_reply_is_an_error_without_data_in_it() {
    let replies = [
        "652 05 62 A0 02 01 01",          // other identifier
        "652 10 14 62 A0 01 54 45 53",    // cut off
        "652 03 62 A0 01",                // no data
        "652 04 62 A0 01 01 <DATA ERROR", // adapter saw a bad frame
        "BUFFER FULL",
        "652 03 7F 22 78",
        "7E8 04 62 A0 01 01 00 00 00", // another unit
        "652 04 62 A0 01 01\r653 04 62 A0 01 01",
    ];
    for reply in replies {
        let text = match one_zone(&[("22A001", reply)], "A001") {
            Ok(zones) => {
                let zone = &zones.zones[0];
                assert!(!zone.ok && zone.raw.is_none(), "{reply:?}");
                zone.reason.clone().unwrap()
            }
            Err(error) => error,
        };
        assert!(!text.contains("54 45") && !text.contains("A0 01"), "{text}");
    }
}

#[test]
fn a_damaged_reply_is_still_an_answer_from_the_module() {
    let zones = one_zone(&[("22A001", "652 10 14 62 A0 01 54 45 53")], "A001").unwrap();
    let reason = zones.zones[0].reason.as_deref().unwrap();
    assert!(reason.contains("cut off"), "{reason}");
}

#[test]
fn reading_stops_after_five_silences_in_a_row() {
    let silent = ["22A002", "22A003", "22A004", "22A005", "22B001"].map(|c| (c, "NO DATA"));
    let car = car(&silent);
    let log = car.log();
    let zones = read_zones(&config(None), Box::new(car), None, false).unwrap();
    assert!(!zones.complete);
    assert!(zones.zones[0].ok);
    let skipped = zones.zones.iter().find(|z| z.zone == "B002").unwrap();
    assert!(skipped.reason.as_ref().unwrap().starts_with("not tried"));
    assert!(!log.lock().unwrap().iter().any(|c| c == "22B002"));
}

// ---- live values ------------------------------------------------------------------------------------

#[test]
fn live_values_report_unsupported_and_failed_apart() {
    let car = sim(&[("010C", "7E8 03 41 0C 1A 00 00 00 00"), ("0105", "NO DATA")]);
    let names = ["rpm", "coolant_temp", "maf", "control_module_voltage"].map(String::from);
    let live = ops::live(&config(None), car, &names, 3).unwrap();
    let states: Vec<_> = live.readings.iter().map(|r| (r.name, r.state)).collect();
    assert_eq!(
        states,
        [
            ("rpm", "error"),
            ("coolant_temp", "error"),
            ("maf", "unsupported"),
            ("control_module_voltage", "ok"),
        ]
    );
    assert_eq!(live.readings[0].mean, None);
    assert_eq!(live.readings[0].failed, 3);
    let voltage = &live.readings[3];
    assert_eq!(voltage.count, 3);
    assert!(voltage.min < voltage.max);
}

#[test]
fn live_values_of_two_units_are_never_mixed() {
    let car = sim(&[
        (
            "0100",
            "7E9 06 41 00 00 10 00 00 00\r7E8 06 41 00 00 10 00 00 00",
        ),
        (
            "010C",
            "7E9 04 41 0C 1F 40 00 00 00\r7E8 04 41 0C 0F A0 00 00 00",
        ),
    ]);
    let live = ops::live(&config(None), car, &["rpm".to_owned()], 4).unwrap();
    let rpm = &live.readings[0];
    assert_eq!(rpm.control_unit.as_deref(), Some("7E8"));
    assert_eq!(
        (rpm.min, rpm.mean, rpm.max),
        (Some(1000.0), Some(1000.0), Some(1000.0))
    );
    assert_eq!(rpm.count, 4);
    assert!(live.notes.iter().any(|n| n.contains("2 control units")));
}

#[test]
fn a_wider_range_stated_by_the_car_is_applied() {
    let ranges = [
        ("0100", "7E8 06 41 00 00 20 00 01 00"),
        ("0120", "7E8 06 41 20 00 00 00 01 00"),
        ("0140", "7E8 06 41 40 00 02 00 00 00"),
        ("014F", "7E8 06 41 4F 00 00 00 4D 00"),
        ("010B", "7E8 03 41 0B 7F 00 00 00 00"),
    ];
    let names = ["intake_map".to_owned()];
    let live = ops::live(&config(None), sim(&ranges), &names, 1).unwrap();
    assert_eq!(live.readings[0].mean, Some(383.49));

    // Supported but unreadable: the value cannot be trusted.
    let mut unread = car(&ranges);
    unread.answer("014F", "NO DATA");
    let live = ops::live(&config(None), Box::new(unread), &names, 1).unwrap();
    assert_eq!(live.readings[0].state, "error");
    assert_eq!(live.readings[0].mean, None);
}

#[test]
fn arguments_are_checked_before_anything_is_sent() {
    let car = Simulator::new();
    let log = car.log();
    let names = ["rpm\rATZ".to_owned()];
    assert!(ops::live(&config(None), Box::new(car), &names, 1).is_err());
    assert!(log.lock().unwrap().is_empty());
}

// ---- identity ---------------------------------------------------------------------------------------

#[test]
fn identity_data_does_not_appear_unless_asked_for() {
    let zones = read_zones(&config(None), sim(&[]), None, false).unwrap();
    let json = serde_json::to_string(&zones).unwrap();
    for secret in ["TEST000", "54 45 53 54", "SIMSN", "53 49 4D 53 4E"] {
        assert!(!json.contains(secret), "{secret}");
    }
    let shown = read_zones(&config(None), sim(&[]), Some("F190"), true).unwrap();
    let json = serde_json::to_string(&shown).unwrap();
    assert!(json.contains("TEST0000000000001"));
}

/// A VIN stored in a zone that no definition marks as identity.
const VIN_IN_A_BLOCK: (&str, &str) = (
    "22A005",
    "652 10 14 62 A0 05 54 45 53\r652 21 54 30 30 30 30 30 30\r652 22 30 30 30 30 30 30 31",
);

#[test]
fn identity_found_in_the_data_is_hidden_and_not_saved() {
    let zones = one_zone(&[VIN_IN_A_BLOCK], "A005").unwrap();
    assert!(zones.zones[0].masked && zones.zones[0].raw.is_none());

    let dir = scratch("vin");
    let written = backup::save(&config(None), sim(&[VIN_IN_A_BLOCK]), "bsi", &dir).unwrap();
    let text = std::fs::read_to_string(&written.file).unwrap();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    let saved = file["zones"].as_array().unwrap();
    assert!(!saved.iter().any(|z| z["zone"] == "A005"));
    assert!(!text.contains("54 45 53"));
    assert!(written.omitted.iter().any(|o| o.zone == "A005"));
    std::fs::remove_dir_all(dir).unwrap();
}

// ---- backup and diff ----------------------------------------------------------------------------------------

#[test]
fn backup_is_private_skips_identity_and_diff_shows_the_change() {
    let dir = scratch("diff");
    let save = |name: &str, misbehave: &[(&str, &str)]| {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).unwrap();
        let car = car(misbehave);
        let log = car.log();
        let written = backup::save(&config(None), Box::new(car), "bsi", &dir).unwrap();
        let log = log.lock().unwrap();
        assert!(!log.iter().any(|c| c == "22F190" || c == "22F18C"));
        written
    };
    let first = save("a", &[]);
    let second = save(
        "b",
        &[
            ("22A002", "652 04 62 A0 02 01"),
            ("22A003", "652 03 7F 22 31"),
        ],
    );
    assert_eq!(first.source, Source::Simulator);
    let mode = std::fs::metadata(&first.file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = std::fs::read_to_string(&first.file).unwrap();
    assert!(!text.contains("TEST000") && !text.contains("54 45 53 54"));
    assert_eq!(std::fs::read_dir(dir.join("a")).unwrap().count(), 1);

    let diff = backup::diff(&first.file, &second.file, Some(&fixtures())).unwrap();
    assert_eq!(diff.source, "simulator");
    assert_eq!(diff.changes.len(), 1);
    let change = &diff.changes[0];
    assert_eq!(change.before.as_deref(), Some("02"));
    assert_eq!(change.after.as_deref(), Some("01"));
    assert_eq!(change.fields[0].after.decoded, Some("15 seconds".into()));
    let unread: Vec<&str> = diff.not_compared.iter().map(|n| n.zone.as_str()).collect();
    assert_eq!(unread, ["A003", "B003", "B004"]);
    assert_eq!(diff.never_saved, ["F18C", "F190"]);

    let raw_only = backup::diff(&first.file, &second.file, None).unwrap();
    assert!(raw_only.changes[0].fields.is_empty() && !raw_only.notes.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A backup file as someone might have edited it.
fn edited(dir: &Path, name: &str, zones: &str) -> PathBuf {
    let file = dir.join(name);
    let text = format!(
        r#"{{"argamak_backup": 1, "source": "simulator", "profile": "psa-aee2010",
        "module": "bsi", "time": "2026-01-01T00:00:00Z", "zones": [{zones}], "omitted": []}}"#
    );
    std::fs::write(&file, text).unwrap();
    file
}

#[test]
fn diff_masks_names_data_and_errors_without_definitions() {
    let dir = scratch("masked");
    let zone = |name: &str, raw: &str, error: &str| {
        format!(
            r#"{{"zone": "A006", "name": "{name}", "session": null, "raw": {raw}, "error": {error}}}"#
        )
    };
    let cases = [
        (
            zone("UnitSerialNumber", "\"53 4E 30 31\"", "null"),
            zone("UnitSerialNumber", "\"53 4E 30 32\"", "null"),
            "53 4E",
        ),
        (
            zone("UnitSerialNumber", "null", "\"SECRET-7\""),
            zone("UnitSerialNumber", "null", "\"SECRET-7\""),
            "SECRET-7",
        ),
        (
            zone("x", "null", "\"TEST0000000000001\""),
            zone("x", "\"01\"", "null"),
            "TEST000",
        ),
        (
            zone("TEST0000000000001", "\"01\"", "null"),
            zone("TEST0000000000001", "\"02\"", "null"),
            "TEST000",
        ),
    ];
    for (first, second, secret) in cases {
        let first = edited(&dir, "a.json", &first);
        let second = edited(&dir, "b.json", &second);
        let diff = backup::diff(&first, &second, None).unwrap();
        let json = serde_json::to_string(&diff).unwrap();
        assert!(!json.contains(secret), "{json}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn damaged_backups_are_refused_without_quoting_them() {
    let dir = scratch("damaged");
    let zone = |id: &str, raw: &str, error: &str| {
        format!(
            r#"{{"zone": "{id}", "name": "x", "session": null, "raw": {raw}, "error": {error}}}"#
        )
    };
    let good = zone("A001", "\"01\"", "null");
    for zones in [
        format!("{good}, {good}"),
        format!("{good}, {}", zone("a001", "\"02\"", "null")),
        zone("A001", "\"\"", "null"),
        zone("A001", "\"0\"", "null"),
        zone("A001", "null", "null"),
        zone("A001", "\"01\"", "\"x\""),
        zone("ZZ", "\"01\"", "null"),
        zone("A001", "\"01\"", "null").replace("\"x\"", "7777777"),
    ] {
        let file = edited(&dir, "a.json", &zones);
        let error = backup::diff(&file, &file, None).err().expect(&zones);
        assert!(!error.contains("7777777"), "{error}");
    }
    let large = dir.join("large.json");
    std::fs::write(&large, " ".repeat(5 * 1024 * 1024)).unwrap();
    assert!(backup::diff(&large, &large, None).is_err_and(|e| e.contains("large")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_silent_module_leaves_no_backup() {
    let dir = scratch("silent");
    let mut car = Box::new(Simulator::new());
    for did in [
        "F080", "A001", "A002", "A003", "A004", "A005", "B001", "B002", "B003", "B004",
    ] {
        car.answer(&format!("22{did}"), "NO DATA");
    }
    assert!(backup::save(&config(None), car, "bsi", &dir).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Answers the `nth` time `command` is written with silence.
struct SilentOn {
    car: Simulator,
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    command: &'static str,
    nth: usize,
    done: bool,
}

impl SilentOn {
    fn new(car: Simulator, command: &'static str, nth: usize) -> Box<SilentOn> {
        let log = car.log();
        Box::new(SilentOn {
            car,
            log,
            command,
            nth,
            done: false,
        })
    }
}

impl Transport for SilentOn {
    fn send(&mut self, command: &Command) -> io::Result<()> {
        self.car.send(command)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let now = {
            let log = self.log.lock().unwrap();
            log.last().is_some_and(|c| c == self.command)
                && log.iter().filter(|c| *c == self.command).count() == self.nth
        };
        if now && !self.done {
            self.done = true;
            while self.car.receive(timeout)?.is_some() {}
            return Ok(Some(b"NO DATA\r\r>".to_vec()));
        }
        self.car.receive(timeout)
    }
    fn source(&self) -> Source {
        Source::Simulator
    }
}

#[test]
fn nothing_is_sent_when_the_session_cannot_be_renewed() {
    let mut car = Simulator::new();
    car.slow("22B004", Duration::from_millis(4100));
    let log = car.log();
    let car = SilentOn::new(car, "1003", 2);
    let zones = read_zones(&config(None), car, None, false).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.last().map(String::as_str), Some("1003"), "{log:?}");
    assert!(zones.notes.iter().any(|n| n.contains("not confirmed")));
}

// ---- follow-up review ---------------------------------------------------------------------

#[test]
fn every_list_is_judged_by_every_unit_heard_in_any_of_them() {
    let both = "7E8 02 43 00 00 00 00 00 00\r7E9 02 43 00 00 00 00 00 00";
    let faults = ops::faults(
        &config(None),
        sim(&[("03", both), ("07", "7E8 02 47 00 00 00 00 00 00")]),
    )
    .unwrap();
    assert!(faults.stored.ok);
    assert!(!faults.pending.ok && faults.pending.codes.is_none());

    // A unit first heard in a later list makes the earlier ones incomplete.
    let later = [(
        "07",
        "7E8 02 47 00 00 00 00 00 00\r7E9 02 47 00 00 00 00 00 00",
    )];
    let faults = ops::faults(&config(None), sim(&later)).unwrap();
    assert!(!faults.stored.ok && faults.stored.reason.unwrap().contains("7E9"));
    // ... even when that later reply is unusable as a whole.
    let lost = [("07", "7E9 02 47 00 00 00 00 00 00\rBUFFER FULL")];
    let faults = ops::faults(&config(None), sim(&lost)).unwrap();
    assert!(!faults.stored.ok);
}

#[test]
fn pending_survives_whatever_else_arrived() {
    for rest in [
        "BUFFER FULL",
        "nonsense",
        "652 05 62 A0 02 01 01",
        "653 04 62 A0 01 01",
        "652 10 14 62 A0 01 54 45 53",
    ] {
        let reply = format!("652 03 7F 22 78\r{rest}");
        let car = car(&[("22A001", &reply)]);
        let log = car.log();
        let _ = read_zones(&config(None), Box::new(car), None, false);
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{rest}");
    }
    let car = car(&[("03", "7E8 03 7F 03 78 00 00 00 00\rBUFFER FULL")]);
    let log = car.log();
    let _ = ops::faults(&config(None), Box::new(car));
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

#[test]
fn unexpected_data_after_the_prompt_ends_the_connection() {
    for stray in ["LV RESET", "ELM327 v1.5", "652 04 62 A0 01 00", "?"] {
        let reply = format!("652 04 62 A0 01 01\r\r>{stray}");
        let car = car(&[("22A001", &reply)]);
        let log = car.log();
        let zones = read_zones(&config(None), Box::new(car), None, false).unwrap();
        assert!(zones.zones[0].ok && !zones.complete, "{stray}");
        assert_eq!(sent_after(&log, "22A001"), [""; 0], "{stray}");
    }
    // Blank space and a bare second prompt are harmless.
    let reply = "652 04 62 A0 01 01\r\r>\r\n >";
    let zones = read_zones(&config(None), sim(&[("22A001", reply)]), None, false).unwrap();
    assert!(zones.zones[1].ok);
}

#[test]
fn diff_never_prints_the_name_of_a_masked_zone() {
    let dir = scratch("names");
    for name in [
        "unitserialnumber",
        "Unit serial SN01",
        "ecuvin",
        "TEST0000000000001 block",
    ] {
        let zone = |raw: &str| {
            format!(
                r#"{{"zone": "A006", "name": "{name}", "session": null, "raw": "{raw}", "error": null}}"#
            )
        };
        let first = edited(&dir, "a.json", &zone("53 4E 30 31"));
        let second = edited(&dir, "b.json", &zone("53 4E 30 32"));
        let diff = backup::diff(&first, &second, None).unwrap();
        let json = serde_json::to_string(&diff).unwrap();
        assert!(!json.contains("53 4E") && !json.contains(name), "{json}");
        assert_eq!(diff.changes[0].zone, "A006");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_return_to_the_default_session_makes_the_result_incomplete() {
    let zones = one_zone(&[("1001", "NO DATA")], "B001").unwrap();
    assert!(zones.zones[0].ok && !zones.complete);

    // The only zone falls silent on the retry: the warning stays in the error.
    // The unit does not identify itself either, so its kind is named; the first
    // refusal after that silence is asked twice.
    let unidentified = car(&[("1001", "NO DATA"), ("22F080", "NO DATA")]);
    let car = SilentOn::new(unidentified, "22B001", 3);
    let named = Config {
        definitions: Some("BSI2010".into()),
        ..config(None)
    };
    let error = read_zones(&named, car, Some("B001"), false).err().unwrap();
    assert!(error.contains("default session"), "{error}");

    // A backup with nothing in it keeps the warning too.
    let mut refusing = car_with_every_zone_refused();
    refusing.answer("1001", "NO DATA");
    let dir = scratch("cleanup");
    let error = backup::save(&config(None), Box::new(refusing), "bsi", &dir)
        .err()
        .unwrap();
    assert!(error.contains("default session"), "{error}");

    let car = sim(&[("1001", "NO DATA")]);
    let written = backup::save(&config(None), car, "bsi", &dir).unwrap();
    assert_eq!(serde_json::to_value(&written).unwrap()["complete"], false);
    std::fs::remove_dir_all(dir).unwrap();
}

fn car_with_every_zone_refused() -> Simulator {
    let mut car = Simulator::new();
    for did in [
        "A001", "A002", "A003", "A004", "A005", "B001", "B002", "B003", "B004",
    ] {
        car.answer(&format!("22{did}"), "652 03 7F 22 31");
    }
    car
}

#[test]
fn a_unit_that_never_listed_a_value_is_not_believed() {
    let car = sim(&[
        ("0100", "7E9 06 41 00 00 20 00 00 00"),
        (
            "010B",
            "7E8 03 41 0B 10 00 00 00 00\r7E9 03 41 0B 64 00 00 00 00",
        ),
    ]);
    let live = ops::live(&config(None), car, &["intake_map".to_owned()], 2).unwrap();
    assert_eq!(live.readings[0].control_unit.as_deref(), Some("7E9"));
    assert_eq!(live.readings[0].mean, Some(100.0));
}

/// With `slow` answered late once, the session is renewed right before `next`.
fn renewed_between(slow: &str, next: &str) {
    let mut car = Simulator::new();
    car.slow(slow, Duration::from_millis(4100));
    let log = car.log();
    read_zones(&config(None), Box::new(car), None, false).unwrap();
    let log = log.lock().unwrap();
    let again = log.windows(3).any(|w| w == [slow, "1003", next]);
    assert!(again, "{slow}: {log:?}");
}

#[test]
fn session_age_counts_from_the_request_not_from_the_answer() {
    renewed_between("22B002", "22B003");
}

#[test]
fn a_late_session_answer_is_renewed_before_the_first_retry() {
    renewed_between("1003", "22B001");
}
