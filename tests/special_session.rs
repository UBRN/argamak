//! The extended diagnostic session of a unit (request 10 03) is opened only when a person allowed it for that
//! one unit, and never for a unit people's safety hangs on. Every way of reading is tried here.

mod common;

use argamak::car::{Config, Session};
use argamak::change::{Change, Workshop};
use argamak::common::Source;
use argamak::knowledge;
use argamak::link::sim::Simulator;
use argamak::link::{ChangeTransport, Line, Target, Transport};
use argamak::read;
use common::{Desk, Log, car, config, fixtures, logged, psa, scratch, times, with_session};
use serde_json::Value;
use std::io;
use std::path::Path;
use std::time::Duration;

const OPEN: &str = "1003";
const OPTION: &str = "--special-session";

/// The refusals after which another session may help: conditions, range, access, and twice "not in this one".
const REFUSALS: [&str; 5] = ["22", "31", "33", "7E", "7F"];

/// Everything this unit can be asked is refused.
fn refusing(id: &str, code: &str) -> Vec<(String, String)> {
    let zones = [
        "F080", "F18C", "F190", "2901", "A001", "A002", "A003", "A004", "A005", "B001", "B002",
        "B003", "B004",
    ];
    let mut all: Vec<(String, String)> = zones
        .iter()
        .map(|zone| (format!("22{zone}"), format!("{id} 03 7F 22 {code}")))
        .collect();
    all.push(("190209".into(), format!("{id} 03 7F 19 {code}")));
    all
}

fn pairs(all: &[(String, String)]) -> Vec<(&str, &str)> {
    all.iter()
        .map(|(ask, answer)| (&ask[..], &answer[..]))
        .collect()
}

fn text(result: Result<impl serde::Serialize, String>) -> String {
    result.map_or_else(
        |reason| reason,
        |found| serde_json::to_string(&found).unwrap(),
    )
}

/// One way of reading, what it said, and what was sent for it.
struct Way {
    name: &'static str,
    said: String,
    log: Log,
}

/// Reads one unit in every way there is.
fn every_way(config: &Config, module: &str, misbehave: &[(&str, &str)]) -> Vec<Way> {
    // The kind is named, so that a unit that does not say what it is gets asked for its settings too.
    let kind = config.profile.module(module).unwrap().variants.first();
    let named = &Config {
        definitions: kind.map(|kind| kind.name.clone()),
        ..config.clone()
    };
    let dir = &scratch(&format!("ways-{module}-{:?}", std::thread::current().id()));
    let modules = &[module.to_owned()];
    type Next<'a> = &'a mut dyn FnMut() -> Box<dyn Transport>;
    type Read<'a> = Box<dyn Fn(Next) -> String + 'a>;
    let ways: [(&'static str, Read); 6] = [
        (
            "identify",
            Box::new(|next| text(read::identify(config, next(), module, false))),
        ),
        (
            "zones",
            Box::new(|next| text(common::read_zones(named, next(), module, None))),
        ),
        (
            "backup",
            Box::new(|next| text(read::save_backup(named, next(), module, dir))),
        ),
        (
            "codes",
            Box::new(|next| text(read::module_faults(config, next(), module))),
        ),
        (
            "report",
            Box::new(|next| {
                let about = read::About::default();
                text(read::test_report(
                    config,
                    about,
                    modules,
                    &mut || Ok(next()),
                ))
            }),
        ),
        (
            "full-read",
            Box::new(|next| {
                let mut open = || Ok(next());
                text(read::full_read(named, modules, &mut open, &mut |_| Ok(())))
            }),
        ),
    ];
    let done = ways.into_iter().map(|(name, read)| {
        let log = Log::default();
        let said = read(&mut || {
            let mut car = car(misbehave);
            car.log_into(log.clone());
            car
        });
        Way { name, said, log }
    });
    let done = done.collect();
    std::fs::remove_dir_all(dir).unwrap();
    done
}

#[test]
fn what_a_unit_refuses_is_not_read_and_the_reason_names_the_option() {
    for code in REFUSALS {
        for way in every_way(&psa(), "bsi", &pairs(&refusing("652", code))) {
            let (name, said) = (way.name, way.said);
            assert_eq!(times(&way.log, OPEN), 0, "{name} {code}");
            assert!(said.contains(&format!("0x{code}")), "{name} {code}: {said}");
            assert!(
                said.contains(&format!("{OPTION} bsi")),
                "{name} {code}: {said}"
            );
        }
    }
}

/// A refusal for another reason is no matter of the session.
#[test]
fn the_option_is_not_offered_where_it_cannot_help() {
    for code in ["10", "11", "12", "13", "25"] {
        for config in [psa(), with_session(psa(), "bsi")] {
            for way in every_way(&config, "bsi", &pairs(&refusing("652", code))) {
                let (name, said) = (way.name, way.said);
                assert_eq!(times(&way.log, OPEN), 0, "{name} {code}");
                assert!(!said.contains(OPTION), "{name} {code}: {said}");
            }
        }
    }
}

#[test]
fn every_way_of_reading_opens_the_session_of_a_unit_that_is_allowed() {
    let allowed = with_session(psa(), "bsi");
    for way in every_way(&allowed, "bsi", &pairs(&refusing("652", "7F"))) {
        let (name, said) = (way.name, way.said);
        assert_eq!(opened(&way.log), ["752"], "{name}");
        assert!(!said.contains(OPTION), "{name}: {said}");
        assert!(said.contains("in the extended session"), "{name}: {said}");
    }
    // A unit that does not open it says why.
    let mut refused = refusing("652", "7F");
    refused.push((OPEN.into(), "652 03 7F 10 22".into()));
    for way in every_way(&allowed, "bsi", &pairs(&refused)) {
        let (name, said) = (way.name, way.said);
        assert!(said.contains("session was not opened"), "{name}: {said}");
        assert!(!said.contains(OPTION), "{name}: {said}");
    }
}

/// The units that a request for the extended session went to.
fn opened(log: &Log) -> Vec<String> {
    let mut to = String::new();
    let mut found = Vec::new();
    for line in log.lock().unwrap().iter() {
        match line.strip_prefix("ATSH ") {
            Some(header) => to = header.to_owned(),
            None if line == OPEN => found.push(to.clone()),
            None => {}
        }
    }
    found.dedup();
    found
}

#[test]
fn a_yes_counts_for_the_unit_it_was_given_for_only() {
    for (allowed, header) in [("bsi", "752"), ("ivi", "764")] {
        let config = with_session(psa(), allowed);
        for (module, id) in [("bsi", "652"), ("ivi", "664")] {
            for way in every_way(&config, module, &pairs(&refusing(id, "7F"))) {
                let expected: &[&str] = if module == allowed { &[header] } else { &[] };
                let (name, log) = (way.name, way.log);
                assert_eq!(opened(&log), expected, "{name} {module}, {allowed} allowed");
            }
        }
    }
    // In one command, whichever comes first. Of the simulated units only the body computer has codes.
    for order in [["bsi", "ivi"], ["ivi", "bsi"]] {
        let modules = order.map(str::to_owned);
        for (allowed, header) in [("bsi", "752"), ("ivi", "764")] {
            let config = with_session(psa(), allowed);
            let log = Log::default();
            let mut open = || {
                let mut car = Refusing(car(&[]), String::new());
                car.0.log_into(log.clone());
                Ok(Box::new(car) as Box<dyn Transport>)
            };
            read::full_read(&config, &modules, &mut open, &mut |_| Ok(())).unwrap();
            assert_eq!(opened(&log), [header], "{order:?}");
            log.lock().unwrap().clear();
            let about = read::About::default();
            read::test_report(&config, about, &modules, &mut open).unwrap();
            assert_eq!(opened(&log), [header], "{order:?}");
        }
    }
}

/// A car of which both PSA units refuse to be identified in the default session.
struct Refusing(Box<Simulator>, String);

impl Transport for Refusing {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        if let Some(from) = line.text().strip_prefix("ATCRA ") {
            self.1 = from.to_owned();
        }
        if line.text() == "22F080" {
            self.0.answer("22F080", &format!("{} 03 7F 22 7F", self.1));
        }
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        self.0.source()
    }
}

/// Even when the list of allowed units was not checked by anybody.
#[test]
fn a_safety_unit_never_gets_the_session() {
    for (profile, modules) in [
        (
            "psa-aee2010",
            &[("abs", "68D"), ("airbag", "644"), ("steering", "695")][..],
        ),
        ("audi-mqb", &[("steering", "77C"), ("awd", "779")]),
        ("audi-b8", &[("airbag", "77F"), ("steering", "77C")]),
    ] {
        for (module, id) in modules {
            for code in REFUSALS {
                let allowed = with_session(config(profile, None), module);
                let found = allowed.profile.module(module).unwrap();
                assert!(found.safety, "{module}");
                for way in every_way(&allowed, module, &pairs(&refusing(id, code))) {
                    let (name, said) = (way.name, way.said);
                    assert_eq!(times(&way.log, OPEN), 0, "{name} {module} {code}");
                    assert!(!said.contains(OPTION), "{name} {module}: {said}");
                }
            }
        }
    }
}

/// A gap, a request that is sent again, and a connection that breaks: none of them is a way in.
#[test]
fn nothing_that_repeats_or_reconnects_opens_the_session() {
    let mut slow = car(&[]);
    slow.slow("22B004", Duration::from_millis(4100));
    let log = slow.log();
    let zones = common::read_zones(&psa(), slow, "bsi", None).unwrap();
    assert_eq!(times(&log, OPEN), 0, "after a gap");
    assert_eq!(zones.session, "default");

    let refusal = "652 03 7F 22 7F 00 00 00 00";
    for odd in [
        "STOPPED",
        "NO DATA",
        "BUFFER FULL",
        "652 03 7F 22 21 00 00 00 00",
        "652 04 62 A0 0",
    ] {
        let log = Log::default();
        let mut open = || {
            let mut car = car(&[("22F18C", refusal), ("190209", "652 03 7F 19 7F")]);
            car.answer_first("22F080", odd);
            car.answer_first("22F190", odd);
            car.answer("22A001", refusal);
            car.log_into(log.clone());
            Ok(car as Box<dyn Transport>)
        };
        let modules = ["bsi".to_owned()];
        read::full_read(&psa(), &modules, &mut open, &mut |_| Ok(())).unwrap();
        read::test_report(&psa(), read::About::default(), &modules, &mut open).unwrap();
        assert_eq!(times(&log, OPEN), 0, "{odd}");
    }
}

#[test]
fn every_result_says_which_session_was_used() {
    let refusal = [("190209", "652 03 7F 19 7F")];
    for (config, refused, session) in [
        (psa(), &[][..], "default"),
        (with_session(psa(), "bsi"), &refusal[..], "extended"),
    ] {
        let config = Config {
            definitions: Some("BSI2010_EV".into()),
            ..config
        };
        let dir = scratch(&format!("which-{session}"));
        let next = || {
            let mut car = car(&[]);
            for (ask, answer) in refused {
                car.answer_first(ask, answer);
            }
            if session == "extended" {
                car.answer_first("22F080", "652 03 7F 22 7F");
            }
            car as Box<dyn Transport>
        };
        let found = [
            serde_json::to_value(read::identify(&config, next(), "bsi", false).unwrap()),
            serde_json::to_value(common::read_zones(&config, next(), "bsi", Some("A001")).unwrap()),
            serde_json::to_value(read::save_backup(&config, next(), "bsi", &dir).unwrap()),
            serde_json::to_value(read::module_faults(&config, next(), "bsi").unwrap()),
        ];
        std::fs::remove_dir_all(dir).unwrap();
        for found in found {
            let found = found.unwrap();
            assert_eq!(found["session"], session, "{found}");
        }
        let modules = ["bsi".to_owned()];
        let mut open = || Ok(next());
        let full = read::full_read(&config, &modules, &mut open, &mut |_| Ok(())).unwrap();
        let shown = serde_json::to_value(full.summary(Path::new("x"))).unwrap();
        let of_unit = |part: &&Value| part["what"].as_str().unwrap().starts_with("bsi");
        for part in shown["parts"].as_array().unwrap().iter().filter(of_unit) {
            assert_eq!(part["session"], session, "{part}");
        }
        let mut open = || Ok(next());
        let report =
            read::test_report(&config, read::About::default(), &modules, &mut open).unwrap();
        for one in report.checks.iter().filter(|one| one.what.contains("bsi")) {
            assert!(
                one.detail.contains(&format!("{session} session")),
                "{}",
                one.detail
            );
        }
    }
}

// ---- changes of the simulated car ---------------------------------------------------------------------

fn shop(name: &str, zones: bool) -> (Workshop, Log, std::path::PathBuf) {
    let (dir, log) = (scratch(name), Log::default());
    let (memory, seen) = (dir.join("simulator.json"), log.clone());
    let config = Config {
        target: Target::Simulator {
            memory: Some(memory.clone()),
        },
        zones_dir: zones.then(fixtures),
        ..psa()
    };
    let links = move || {
        let mut car = Simulator::with_memory(Some(memory.clone()))?.parked();
        car.log_into(seen.clone());
        Ok(Box::new(car) as Box<dyn ChangeTransport>)
    };
    (
        Workshop::with_links(config, &dir, Box::new(links)).unwrap(),
        log,
        dir,
    )
}

/// One of the settings that is compared before and after is given in the extended session only.
#[test]
fn a_change_still_works_and_its_plan_says_that_the_session_is_opened() {
    for zones in [false, true] {
        let (mut shop, log, dir) = shop("special-change", zones);
        let light = Change {
            zone: 0x2327,
            field: "welcome_light".into(),
            choice: "on".into(),
        };
        let plan = shop.plan("bsi", &light).unwrap();
        assert_eq!(serde_json::to_value(&plan).unwrap()["session"], "extended");
        let done = shop
            .apply(&plan.plan, &mut |plan| Some(plan.phrase.clone()))
            .unwrap();
        assert_eq!(done.state, "verified", "{}", done.text);
        assert_eq!(opened(&log), ["752"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_person_reads_in_the_plan_that_the_session_is_opened() {
    let desk = Desk::new("special-plan");
    let plan = ["plan", "bsi", "2327", "welcome_light", "on"];
    let output = desk.run(&[&["--profile", "psa-aee2010"], &plan[..]].concat());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("extended session of bsi"), "{text}");
}

#[test]
fn a_change_does_not_reach_a_safety_unit() {
    let (mut shop, log, dir) = shop("special-safety", true);
    for module in ["abs", "airbag", "steering"] {
        let change = Change {
            zone: 0x2327,
            field: "welcome_light".into(),
            choice: "on".into(),
        };
        assert!(shop.plan(module, &change).is_err());
    }
    assert!(log.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unlocking_asks_for_the_same_permission() {
    let profile = knowledge::load("psa-aee2010").unwrap();
    for (config, module) in [
        (psa(), "bsi"),
        (with_session(psa(), "ivi"), "bsi"),
        (with_session(psa(), "airbag"), "airbag"),
    ] {
        let (car, log) = logged(&[]);
        let link: Box<dyn ChangeTransport> = car;
        let mut session = Session::open(&config, link, profile.module(module).unwrap()).unwrap();
        assert!(session.unlock(0xB4E0).is_err(), "{module}");
        assert_eq!(times(&log, OPEN) + times(&log, "2703"), 0, "{module}");
    }
}
