//! `argamak report`: what a person pastes into an issue after trying a car.

mod common;

use argamak::car::Config;
use argamak::common::Source;
use argamak::link::Transport;
use argamak::read::{self, About, TestReport};
use common::{Log, car, config, psa, vehicle, with_session};
use std::process::Command;

fn about() -> About {
    About {
        car: Some("Opel Corsa F 1.2".into()),
        year: Some(2021),
        adapter: Some("Vgate iCar Pro".into()),
    }
}

fn report(
    config: &Config,
    modules: &[&str],
    mut open: impl FnMut() -> Box<dyn Transport>,
) -> TestReport {
    let modules: Vec<String> = modules.iter().map(|name| (*name).to_owned()).collect();
    read::test_report(config, about(), &modules, &mut || Ok(open())).unwrap()
}

fn found<'a>(report: &'a TestReport, what: &str) -> &'a read::Check {
    let check = report.checks.iter().find(|check| check.what == what);
    check.unwrap_or_else(|| panic!("{what} is not in the report"))
}

#[test]
fn it_says_what_answered_and_what_did_not() {
    // The gearbox does not give its permanent codes, and the body computer is silent.
    let faulty = [
        (
            "0100",
            "7E8 06 41 00 9E 3E 80 01 00\r7E9 06 41 00 80 00 00 00 00",
        ),
        (
            "03",
            "7E8 04 43 01 01 71 00 00 00\r7E9 02 43 00 00 00 00 00 00",
        ),
        (
            "07",
            "7E8 02 47 00 00 00 00 00 00\r7E9 02 47 00 00 00 00 00 00",
        ),
        ("0A", "7E8 02 4A 00 00 00 00 00 00"),
        ("22F080", "NO DATA"),
    ];
    let report = report(&psa(), &["bsi"], || vehicle(&faulty));
    assert_eq!(report.source, Source::Vehicle);
    assert!(found(&report, "standard OBD-II").answered);
    assert!(
        found(&report, "standard OBD-II")
            .detail
            .contains("7E8, 7E9")
    );
    assert!(found(&report, "stored fault codes").answered);
    let permanent = found(&report, "permanent fault codes");
    assert!(!permanent.answered && permanent.detail.contains("7E9"));
    assert!(found(&report, "live rpm").answered);
    let body = found(&report, "module bsi");
    assert!(
        !body.answered && body.detail.contains("NO DATA"),
        "{}",
        body.detail
    );
}

#[test]
fn a_named_module_is_identified_and_a_safety_module_gives_its_codes() {
    let log = Log::default();
    let open = || {
        let mut car = car(&[]);
        car.log_into(log.clone());
        car as Box<dyn Transport>
    };
    let report = report(&psa(), &["ivi", "abs"], open);
    assert!(found(&report, "module ivi").detail.contains("RCC"));
    assert!(found(&report, "module abs fault codes").answered);
    // Only what was named is asked: there is no scan.
    let sent = log.lock().unwrap();
    for (header, asked) in [
        ("ATSH 764", 2), // for its kind, and for its codes
        ("ATSH 6AD", 1),
        ("ATSH 752", 0),
        ("ATSH 744", 0),
    ] {
        assert_eq!(
            sent.iter().filter(|line| *line == header).count(),
            asked,
            "{header}"
        );
    }
}

#[test]
fn a_mute_adapter_is_a_report_too() {
    let mute = [("ATZ", "OBDII v1.5")];
    let report = report(&psa(), &["bsi"], || vehicle(&mute));
    assert_eq!(report.checks.len(), 1, "nothing else can be asked");
    let adapter = found(&report, "adapter");
    assert!(!adapter.answered && adapter.detail.contains("ELM327"));
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_argamak"));
    let store = std::env::temp_dir().join("argamak-no-such-store");
    let command = command
        .env("ARGAMAK_STORE", store)
        .args(["--profile", "psa-aee2010"]);
    let output = command.args(args).output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

#[test]
fn the_text_can_be_pasted_and_holds_nothing_private() {
    let car = [
        "--car",
        "Opel Corsa F",
        "--year",
        "2021",
        "--adapter",
        "Vgate iCar Pro",
    ];
    let (code, text, aside) = run(&[&["report", "--module", "bsi"][..], &car].concat());
    assert_eq!(code, Some(0), "{aside}");
    for part in [
        "Opel Corsa F",
        "2021",
        "Vgate iCar Pro",
        "simulator",
        "BSI2010_EV",
        "answered:",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    for private in ["SIMSN", "TEST000", "P0171", "/dev/", "/Users/", "/home/"] {
        assert!(!text.contains(private), "{private}: {text}");
    }
    // The reminder is not part of what is pasted.
    assert!(aside.contains("before you post") && !text.contains("before you post"));
}

#[test]
fn what_is_missing_is_asked_for_and_a_vin_is_refused() {
    let (_, text, _) = run(&["report"]);
    assert!(text.contains("car: NOT GIVEN"), "{text}");
    let (code, _, error) = run(&["report", "--car", "Corsa W0L000000Y0000001"]);
    assert_eq!(code, Some(1));
    assert!(
        error.contains("vehicle number") && !error.contains("W0L"),
        "{error}"
    );
    assert_eq!(run(&["report", "--module", "engine"]).0, Some(1));
}

#[test]
fn a_vehicle_number_is_refused_however_it_is_typed() {
    let config = psa();
    let refused = |text: &str| {
        let about = About {
            car: Some(text.into()),
            ..About::default()
        };
        read::test_report(&config, about, &[], &mut || Ok(car(&[]) as _)).is_err()
    };
    for number in [
        "Opel w0vzzz00000000001",
        "W0V ZZZ 000 0000 0001",
        "Opel W0V-ZZZ-00000000001",
        "w0v zzz00000000001 Corsa",
        // a group of letters only, which could be a word
        "WVWZZZ 1JZXW000001",
        "WVWZZZ-1JZXW000001",
        "VF3 LCYHZP FS123456",
        "Audi A4 WAUZZZ 8K9BA000001 Avant",
        // whatever is between the groups
        "W0V.ZZZ.00000000001",
        "W0V_ZZZ_00000000001",
        "W0V/ZZZ/00000000001",
        "W0V\tZZZ\t00000000001",
        "W0V\u{a0}ZZZ\u{a0}00000000001",
        "VIN:W0VZZZ00000000001",
        "vinW0VZZZ00000000001",
        // letters that a VIN does not have, typed for the digits they look like
        "WOL 0AHL48 81234567",
        "wol0ahl488I234567",
    ] {
        assert!(refused(number), "{number}");
    }
    for car in [
        "Peugeot 208 1.2 PureTech 130 EAT8",
        "VW Passat Estate 2019",
        "Mazda CX-5 2.2 AWD 2021",
        "Renault Megane 4 1.5 dCi 110 2018",
        "Opel Corsa-e 50 kWh 136 PS 2020",
        "VW T6 2.0 TDB 150 DSG 2021",
    ] {
        assert!(!refused(car), "{car}");
    }
}

/// How often a report opens the adapter when the car gives these answers. The extended session of the body
/// computer is allowed, so that its way out can go wrong too.
fn times_opened(faulty: &[(&str, &str)]) -> (usize, TestReport) {
    let mut opened = 0;
    let config = with_session(psa(), "bsi");
    let report = report(&config, &["bsi", "abs"], || {
        opened += 1;
        vehicle(faulty)
    });
    (opened, report)
}

#[test]
fn one_connection_is_enough_for_a_whole_report() {
    let (opened, report) = times_opened(&[]);
    assert_eq!(opened, 1);
    assert!(report.checks.iter().all(|check| check.answered));
}

#[test]
fn a_step_that_leaves_the_connection_uncertain_gets_a_new_one_for_the_next() {
    let (opened, report) = times_opened(&[("0A", "STOPPED")]);
    // Both rounds of the lists end like that, and what comes after them goes on.
    assert_eq!(opened, 3);
    assert!(found(&report, "stored fault codes").answered);
    assert!(!found(&report, "permanent fault codes").answered);
    assert!(found(&report, "live rpm").answered);
    assert!(found(&report, "module abs fault codes").answered);
}

/// An adapter that starts once and then no longer says what it is.
struct Forgetful(Box<argamak::link::sim::Simulator>, usize);

impl Transport for Forgetful {
    fn send(&mut self, line: &argamak::link::Line) -> std::io::Result<()> {
        if line.text() == "ATZ" {
            self.1 += 1;
            if self.1 == 2 {
                self.0.answer("ATZ", "HELLO");
            }
        }
        self.0.send(line)
    }
    fn receive(&mut self, timeout: std::time::Duration) -> std::io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        self.0.source()
    }
}

#[test]
fn an_adapter_that_fails_its_reset_is_not_used_again() {
    let mut opened = 0;
    let report = report(&psa(), &["bsi", "abs"], || {
        opened += 1;
        match opened {
            1 => Box::new(Forgetful(car(&[]), 0)) as Box<dyn Transport>,
            _ => vehicle(&[]),
        }
    });
    assert_eq!(opened, 2);
    assert!(found(&report, "live rpm").answered);
    assert!(found(&report, "module abs fault codes").answered);
}

#[test]
fn a_module_that_may_still_be_in_its_extended_session_is_said_and_gets_a_new_connection() {
    for left in ["NO DATA", "652 03 7F 10 22 00 00 00 00"] {
        let faulty = [("22F080", "652 03 7F 22 31 00 00 00 00"), ("1001", left)];
        let (opened, report) = times_opened(&faulty);
        assert_eq!(opened, 2, "{left}");
        let body = &found(&report, "module bsi").detail;
        assert!(body.contains("default session is not confirmed"), "{body}");
    }
}

#[test]
fn an_adapter_that_drops_out_does_not_put_its_name_into_the_report() {
    let mut opened = 0;
    let mut open = || {
        opened += 1;
        match opened {
            1 => Ok(vehicle(&[("0A", "STOPPED")]) as Box<dyn Transport>),
            _ => Err("cannot open /dev/cu.usbserial-SOMEBODY: gone".to_owned()),
        }
    };
    let modules = ["bsi".to_owned()];
    let report = read::test_report(&psa(), about(), &modules, &mut open).unwrap();
    let text = serde_json::to_string(&report).unwrap();
    assert!(
        !text.contains("SOMEBODY") && !text.contains("/dev"),
        "{text}"
    );
    assert!(
        found(&report, "live values").detail.contains("again"),
        "{text}"
    );
}

#[test]
fn an_unknown_kind_of_module_is_reported_without_its_bytes_and_with_its_codes() {
    let unknown = "652 10 09 62 F0 80 12 34 56\r652 21 78 90 41 00 00 00 00";
    let report = report(&psa(), &["bsi"], || vehicle(&[("22F080", unknown)]));
    let body = found(&report, "module bsi");
    assert!(!body.answered && body.detail.contains("no known kind"));
    assert!(!body.detail.contains("12 34"), "{}", body.detail);
    assert!(body.detail.contains("argamak identify"), "{}", body.detail);
    assert!(found(&report, "module bsi fault codes").answered);
}

/// BMW writes the last seven characters of a vehicle number on their own, on papers and on screens.
#[test]
fn a_short_vehicle_number_of_a_bmw_is_refused_and_a_model_name_is_not() {
    let refused_with = |profile: &str, text: &str| {
        let about = About {
            car: Some(text.into()),
            ..About::default()
        };
        let config = config(profile, None);
        read::test_report(&config, about, &[], &mut || Ok(car(&[]) as _)).is_err()
    };
    let refused = |text: &str| refused_with("bmw-fg", text);
    for number in [
        "BMW 320d A123456",
        "a123456",
        "F30 NE12345",
        "X5 (K012345)",
        "BMW, 530e, 5B12345",
        "1234567 X1",
    ] {
        assert!(refused(number), "{number}");
    }
    for name in [
        "BMW 320i",
        "X5 xDrive40i",
        "BMW F30 2016",
        "530e",
        "Opel Corsa F 1.2",
        "Volvo XC60 D4",
        "Audi A4 B8",
        "Q5 8R",
        "Peugeot 3008",
        "Citroen C4",
        "118d sDrive18i M135i 250000 km",
    ] {
        assert!(!refused(name), "{name}");
    }
    assert!(refused_with("mini-f", "F56 A123456"));
    // Other makes do not write it so, and there it is the reading of the odometer.
    for name in ["Corsa F km45000", "Opel Corsa F 1.2 km85000"] {
        assert!(!refused_with("psa-aee2010", name), "{name}");
    }
}
