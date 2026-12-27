//! `argamak report`: what a person pastes into an issue after trying a car.

mod common;

use argamak::car::Config;
use argamak::common::Source;
use argamak::link::Transport;
use argamak::read::{self, About, TestReport};
use common::{Log, car, psa, vehicle};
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
        let car = car(&[]);
        Box::new(Listed {
            car,
            log: log.clone(),
        }) as Box<dyn Transport>
    };
    let report = report(&psa(), &["ivi", "abs"], open);
    assert!(found(&report, "module ivi").detail.contains("RCC"));
    assert!(found(&report, "module abs").answered);
    // Only what was named is asked: there is no scan.
    let sent = log.lock().unwrap();
    for (header, asked) in [
        ("ATSH 764", 1),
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

struct Listed {
    car: Box<argamak::link::sim::Simulator>,
    log: Log,
}

impl Transport for Listed {
    fn send(&mut self, line: &argamak::link::Line) -> std::io::Result<()> {
        self.log.lock().unwrap().push(line.text().to_owned());
        self.car.send(line)
    }
    fn receive(&mut self, timeout: std::time::Duration) -> std::io::Result<Option<Vec<u8>>> {
        self.car.receive(timeout)
    }
    fn source(&self) -> Source {
        self.car.source()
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
