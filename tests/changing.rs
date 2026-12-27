//! Changing settings of the simulated car, through the whole way from a plan to the way back: real
//! store, real adapter text, a car that can be told to misbehave.

mod common;

use argamak::car::Config;
use argamak::change::{Change, PlanView, Workshop};
use argamak::common::Source;
use argamak::link::sim::Simulator;
use argamak::link::{ChangeTransport, Target};
use argamak::read;
use common::{Log, psa, scratch, times};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Tells a simulated car how to misbehave.
type Spoil = fn(&mut Simulator);

const LIGHT: u16 = 0x2327;
const WRITE_LIGHT: &str = "2E232701";

/// A place for the store, and a simulated car that remembers its settings there.
struct Garage(PathBuf);

impl Garage {
    fn new(name: &str) -> Garage {
        Garage(scratch(name))
    }

    fn memory(&self) -> PathBuf {
        self.0.join("simulator.json")
    }

    fn config(&self) -> Config {
        Config {
            target: Target::Simulator {
                memory: Some(self.memory()),
            },
            zones_dir: None,
            ..psa()
        }
    }

    fn open(&self) -> Workshop {
        Workshop::open(self.config(), &self.0).unwrap()
    }

    /// The same store with a parked car that `spoil` has told to misbehave, and what is sent to it.
    fn spoiled(&self, spoil: Spoil) -> (Workshop, Log) {
        let (memory, log) = (self.memory(), Log::default());
        let seen = log.clone();
        let links = move || {
            let mut car = Simulator::with_memory(Some(memory.clone()))?.parked();
            car.log_into(seen.clone());
            spoil(&mut car);
            Ok(Box::new(car) as Box<dyn ChangeTransport>)
        };
        let shop = Workshop::with_links(self.config(), &self.0, Box::new(links)).unwrap();
        (shop, log)
    }

    /// What reading says the zone holds.
    fn holds(&self, module: &str, zone: &str) -> String {
        let config = Config {
            zones_dir: None,
            ..self.config()
        };
        let mut elm = argamak::car::Session::open(
            &config,
            config.target.open().unwrap(),
            config.profile.module(module).unwrap(),
        )
        .unwrap();
        let raw = elm.read(argamak::common::parse_zone_id(zone).unwrap());
        argamak::common::hex(&raw.data.map_err(|e| e.reason).unwrap())
    }
}

impl Drop for Garage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn change(zone: u16, field: &str, choice: &str) -> Change {
    Change {
        zone,
        field: field.into(),
        choice: choice.into(),
    }
}

fn light(choice: &str) -> Change {
    change(LIGHT, "welcome_light", choice)
}

/// A person who types what is asked for.
fn yes(plan: &PlanView) -> Option<String> {
    Some(plan.phrase.clone())
}

fn recover(shop: &mut Workshop) -> Result<argamak::change::Recovered, String> {
    shop.recover(&BTreeSet::new(), "recover zone 2327")
}

#[test]
fn a_change_is_planned_applied_and_taken_back() {
    let garage = Garage::new("change");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    assert_eq!(plan.source, Source::Simulator);
    assert_eq!(
        (plan.old_choice.as_str(), plan.new_choice.as_str()),
        ("off", "on")
    );
    assert_eq!(
        (plan.old_bytes.as_str(), plan.new_bytes.as_str()),
        ("00", "01")
    );
    assert_eq!(plan.phrase, "change zone 2327 welcome_light to on");
    assert_eq!(garage.holds("bsi", "2327"), "00", "a plan changes nothing");

    let done = garage.open().apply(&plan.plan, &mut yes).unwrap();
    assert_eq!(done.state, "verified");
    assert_eq!(done.new_fault_codes, Some(vec![]));
    assert_eq!(garage.holds("bsi", "2327"), "01");
    // The supply voltage of the unit is another one at every look; that is expected.
    assert!(
        done.text.contains("changes by itself: zone DA44"),
        "{}",
        done.text
    );

    let back = garage.open().undo(&mut yes).unwrap();
    assert_eq!(back.state, "verified");
    assert_eq!(garage.holds("bsi", "2327"), "00");
}

#[test]
fn a_setting_is_unlocked_and_written_exactly_once() {
    let garage = Garage::new("once");
    let (mut shop, log) = garage.spoiled(|_| {});
    let plan = shop.plan("bsi", &light("on")).unwrap();
    assert_eq!(times(&log, WRITE_LIGHT), 0);
    shop.apply(&plan.plan, &mut yes).unwrap();
    let sent = log.lock().unwrap().clone();
    let at = |wanted: &str| -> Vec<usize> {
        let found = sent
            .iter()
            .enumerate()
            .filter(|(_, line)| line.starts_with(wanted));
        found.map(|(at, _)| at).collect()
    };
    let (seed, key, write) = (at("2703"), at("2704"), at("2E"));
    assert_eq!((seed.len(), key.len(), write.len()), (1, 1, 1));
    // nothing comes between the key and the value, and the zone is the first thing read after it
    assert_eq!(
        (key[0] + 1, write[0] + 1),
        (
            write[0],
            at("222327").into_iter().find(|at| *at > write[0]).unwrap()
        )
    );
    assert_eq!(
        sent.last().map(String::as_str),
        Some("1001"),
        "back in the default session"
    );
}

#[test]
fn a_person_who_types_something_else_changes_nothing() {
    let garage = Garage::new("typed");
    let (mut shop, log) = garage.spoiled(|_| {});
    let plan = shop.plan("bsi", &light("on")).unwrap();
    let error = shop
        .apply(&plan.plan, &mut |_| Some("yes".into()))
        .unwrap_err();
    assert!(error.contains("change zone 2327"), "{error}");
    let before = log.lock().unwrap().len();
    assert!(shop.apply(&plan.plan, &mut |_| None).is_err());
    assert_eq!(
        log.lock().unwrap().len(),
        before,
        "without an answer nothing is even opened"
    );
    assert_eq!(times(&log, "2703") + times(&log, WRITE_LIGHT), 0);
    // the plan is still good
    shop.apply(&plan.plan, &mut yes).unwrap();
}

#[test]
fn the_car_has_to_stand_still_with_a_good_battery() {
    let cases: [(Spoil, &str); 4] = [
        (
            |car| car.answer("010C", "7E8 04 41 0C 0C 80 00 00 00"),
            "engine is running",
        ),
        (
            |car| car.answer("010D", "7E8 03 41 0D 05 00 00 00 00"),
            "vehicle is moving",
        ),
        (
            |car| car.answer("010D", "NO DATA"),
            "speed could not be read",
        ),
        (|car| car.answer("ATRV", "11.4V"), "11400 mV"),
    ];
    for (spoil, why) in cases {
        let garage = Garage::new("conditions");
        let plan = garage.open().plan("bsi", &light("on")).unwrap();
        let (mut shop, log) = garage.spoiled(spoil);
        let error = shop.apply(&plan.plan, &mut yes).unwrap_err();
        assert!(
            error.contains(why) && error.contains("nothing was written"),
            "{error}"
        );
        assert_eq!(times(&log, "2703") + times(&log, WRITE_LIGHT), 0);
    }
}

#[test]
fn an_answer_that_is_lost_leaves_the_change_open_until_it_is_looked_at() {
    let garage = Garage::new("lost");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    let (mut shop, log) = garage.spoiled(|car| car.hang(WRITE_LIGHT));
    let error = shop.apply(&plan.plan, &mut yes).unwrap_err();
    assert!(error.contains("may or may not have stored it"), "{error}");
    assert_eq!(times(&log, WRITE_LIGHT), 1, "never sent again");
    drop(shop);

    let mut shop = garage.open();
    let open = shop.open_change().unwrap().unwrap();
    assert_eq!(
        (open.zone.as_str(), open.new_choice.as_str()),
        ("2327", "on")
    );
    let refused = shop.plan("bsi", &light("on")).unwrap_err();
    assert!(refused.contains("still open"), "{refused}");
    assert!(shop.recover(&BTreeSet::new(), "yes").is_err());
    let settled = recover(&mut shop).unwrap();
    assert_eq!(settled.state, "verified");
    assert!(
        settled.text.contains("holds the new value"),
        "{}",
        settled.text
    );
    assert!(shop.open_change().unwrap().is_none());
    shop.undo(&mut yes).unwrap();
    assert_eq!(garage.holds("bsi", "2327"), "00");
}

#[test]
fn a_refusal_of_the_unit_is_final_and_explained() {
    let cases: [(Spoil, &str); 4] = [
        // "busy, ask again": a value is not sent again, whatever the unit suggests
        (
            |car| car.answer(WRITE_LIGHT, "652 03 7F 2E 21 00 00 00 00"),
            "code 21",
        ),
        (
            |car| car.answer("2703", "652 03 7F 27 37 00 00 00 00"),
            "still locked",
        ),
        (
            |car| car.answer(WRITE_LIGHT, "652 03 7F 2E 31 00 00 00 00"),
            "does not take this value",
        ),
        (
            |car| car.answer(WRITE_LIGHT, "652 03 7F 2E 22 00 00 00 00"),
            "ignition is on",
        ),
    ];
    for (spoil, why) in cases {
        let garage = Garage::new("refused");
        let plan = garage.open().plan("bsi", &light("on")).unwrap();
        let (mut shop, log) = garage.spoiled(spoil);
        let error = shop.apply(&plan.plan, &mut yes).unwrap_err();
        assert!(
            error.contains(why) && error.contains("was not changed"),
            "{error}"
        );
        assert!(times(&log, "2703") == 1 && times(&log, WRITE_LIGHT) <= 1);
        assert!(
            shop.open_change().unwrap().is_none(),
            "it is proven that nothing changed"
        );
    }
}

#[test]
fn a_restore_shows_every_difference_and_puts_back_what_is_approved() {
    let garage = Garage::new("restore");
    for change in [light("on"), change(0x237A, "auto_lock_speed", "30")] {
        let plan = garage.open().plan("bsi", &change).unwrap();
        garage.open().apply(&plan.plan, &mut yes).unwrap();
    }
    let list = garage.open().snapshots().unwrap();
    assert!(list[0].original && list.iter().filter(|s| s.original).count() == 1);

    let mut shown = 0;
    let mut show = |found: &argamak::change::Restored| shown = found.plans.len();
    let done = garage
        .open()
        .restore(&list[0].snapshot, &mut show, &mut yes)
        .unwrap();
    assert_eq!((shown, done.applied.len()), (2, 2));
    assert!(done.stopped.is_none() && done.applied.iter().all(|one| one.state == "verified"));
    assert_eq!(garage.holds("bsi", "2327"), "00");
    assert_eq!(garage.holds("bsi", "237A"), "0A");
    // The mileage and the voltage differ or not, but nobody plans to change them.
    assert!(done.not_planned.iter().all(|left| left.zone != "2327"));
}

#[test]
fn a_restore_stops_when_the_person_does() {
    let garage = Garage::new("restore-stop");
    for change in [light("on"), change(0x237A, "auto_lock_speed", "30")] {
        let plan = garage.open().plan("bsi", &change).unwrap();
        garage.open().apply(&plan.plan, &mut yes).unwrap();
    }
    let original = garage.open().snapshots().unwrap()[0].snapshot.clone();
    let mut asked = 0;
    let mut once = |plan: &PlanView| {
        asked += 1;
        (asked == 1).then(|| plan.phrase.clone())
    };
    let done = garage
        .open()
        .restore(&original, &mut |_| {}, &mut once)
        .unwrap();
    assert_eq!(done.applied.len(), 1);
    assert!(done.stopped.is_some());
    assert_eq!(garage.holds("bsi", "2327"), "00");
    assert_eq!(garage.holds("bsi", "237A"), "1E");
}

#[test]
fn one_zone_is_planned_back_from_a_snapshot() {
    let garage = Garage::new("plan-restore");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    let mut shop = garage.open();
    let same = shop.plan_restore("bsi", LIGHT, &plan.snapshot).unwrap_err();
    assert!(same.contains("nothing to put back"), "{same}");
    shop.apply(&plan.plan, &mut yes).unwrap();
    let back = shop.plan_restore("bsi", LIGHT, &plan.snapshot).unwrap();
    assert!(back.is_whole_zone() && back.new_bytes == "00");
    shop.apply(&back.plan, &mut yes).unwrap();
    assert_eq!(garage.holds("bsi", "2327"), "00");
    // a snapshot of another module
    let error = shop
        .plan_restore("ivi", 0x2124, &plan.snapshot)
        .unwrap_err();
    assert!(error.contains("another module"), "{error}");
}

#[test]
fn what_is_not_on_the_list_cannot_be_planned() {
    let garage = Garage::new("not-listed");
    let mut shop = garage.open();
    for (zone, why) in [
        (0x2344, "deny list"),
        (0xD503, "deny list"),
        (0xF190, "identity"),
        (0xA001, "not on the list"),
        (0xDA44, "changes by itself"),
    ] {
        let error = shop
            .plan("bsi", &change(zone, "welcome_light", "on"))
            .unwrap_err();
        assert!(error.contains(why), "{zone:04X}: {error}");
    }
    assert!(
        shop.snapshots().unwrap().is_empty(),
        "nothing was even kept"
    );
    let error = shop.plan("bsi", &light("dimmed")).unwrap_err();
    assert!(error.contains("choose from: off, on"), "{error}");
}

#[test]
fn a_safety_module_is_not_even_opened_for_a_change() {
    let garage = Garage::new("safety");
    let (mut shop, log) = garage.spoiled(|_| {});
    for module in ["abs", "airbag", "steering"] {
        let error = shop.plan(module, &light("on")).unwrap_err();
        assert!(error.contains("nothing of module"), "{error}");
    }
    assert!(log.lock().unwrap().is_empty());
}

/// Identification of a multimedia unit of another kind, a NAC.
const NAC: &str = "664 10 19 62 F0 80 99 99 99\r664 21 99 80 00 0D 99 99 99\r\
                   664 22 99 80 00 01 FF FF 00\r664 23 01 00 00 28 53 00 00";

#[test]
fn each_kind_of_unit_has_its_own_settings() {
    let garage = Garage::new("kinds");
    let mut shop = garage.open();
    let plan = shop
        .plan("ivi", &change(0x2124, "brightness_menu", "off"))
        .unwrap();
    shop.apply(&plan.plan, &mut yes).unwrap();
    assert_eq!(garage.holds("ivi", "2124"), "00");
    drop(shop);

    let (mut shop, _) = garage.spoiled(|car| car.answer("22F080", NAC));
    let error = shop
        .plan("ivi", &change(0x2124, "brightness_menu", "on"))
        .unwrap_err();
    assert!(error.contains("NAC"), "{error}");
    drop(shop);
    let (mut shop, _) = garage.spoiled(|car| {
        car.answer("22F080", "652 10 19 62 F0 80 11 22 33\r652 21 44 55 66 77 88 99 AA\r652 22 11 11 11 11 11 11 11\r652 23 11 11 11 11 11 00 00");
    });
    let error = shop.plan("bsi", &light("on")).unwrap_err();
    assert!(error.contains("no known kind"), "{error}");
}

/// The definitions name zones that refuse and one that never answers. They are part of the picture.
#[test]
fn definitions_add_zones_to_watch_even_a_silent_one() {
    let garage = Garage::new("watched");
    let config = Config {
        zones_dir: Some(common::fixtures()),
        ..garage.config()
    };
    let mut shop = Workshop::open(config, &garage.0).unwrap();
    let plan = shop.plan("bsi", &light("on")).unwrap();
    assert_eq!(shop.apply(&plan.plan, &mut yes).unwrap().state, "verified");
}

#[test]
fn a_real_adapter_is_refused_before_anything_is_touched() {
    let garage = Garage::new("vehicle");
    let store = garage.0.join("store");
    for target in [
        Target::Serial {
            path: "/dev/argamak-no-such-port".into(),
            speed: None,
        },
        Target::Ble {
            name: "IOS-Vlink".into(),
        },
    ] {
        let config = Config {
            target,
            ..garage.config()
        };
        let error = Workshop::open(config, &store).err().unwrap();
        assert!(
            error.contains("simulator only") && error.contains("no way"),
            "{error}"
        );
        assert!(!store.exists());
    }
}

fn all_text(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join("first").join(name)).unwrap()
}

#[test]
fn neither_the_log_nor_a_result_says_whose_car_it_is() {
    let garage = Garage::new("private");
    let mut shop = garage.open();
    let plan = shop.plan("bsi", &light("on")).unwrap();
    let done = shop.apply(&plan.plan, &mut yes).unwrap();
    let log = all_text(&garage.0, "attempts.jsonl");
    assert_eq!(log.lines().count(), 2, "started, and how it ended");
    assert!(
        log.contains("\"verified\"") && log.contains("\"zone\":\"2327\""),
        "{log}"
    );
    let results = serde_json::to_string(&(plan, done, shop.snapshots().unwrap())).unwrap();
    // "SIMSN000000042" and "TEST0000000000001", as text, as hex and as a list of numbers
    for secret in [
        "SIMSN",
        "53 49 4D 53",
        "83,73,77,83",
        "TEST000",
        "54 45 53 54",
    ] {
        assert!(
            !log.contains(secret) && !results.contains(secret),
            "{secret}"
        );
    }
}

#[test]
fn a_torn_journal_line_stops_changes_until_a_person_closes_it() {
    let garage = Garage::new("torn");
    drop(garage.open());
    let journal = garage.0.join("first/journal.log");
    std::fs::write(&journal, b"0123 cut off").unwrap();
    let mut shop = garage.open();
    assert!(
        shop.plan("bsi", &light("on"))
            .unwrap_err()
            .contains("recover")
    );
    assert!(shop.open_change().unwrap().is_none());
    assert!(shop.damaged_lines().unwrap() > 0);
    assert!(shop.dismiss_damaged("yes").is_err());
    shop.dismiss_damaged(argamak::change::DISMISS_PHRASE)
        .unwrap();
    assert_eq!(shop.damaged_lines(), Ok(0));
    shop.plan("bsi", &light("on")).unwrap();
}

/// Reading goes through the same simulated car, so it shows what was changed.
#[test]
fn reading_shows_the_changed_car_and_its_engine_runs() {
    let garage = Garage::new("reading");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    garage.open().apply(&plan.plan, &mut yes).unwrap();
    let config = garage.config();
    let names = ["rpm".to_owned()];
    let live = read::live(&config, config.target.open().unwrap(), &names, 1).unwrap();
    assert!(live.readings[0].min.unwrap() > 700.0);
    // a memory that makes no sense is named, not used
    std::fs::write(garage.memory(), "{").unwrap();
    let error = config.target.open().err().unwrap();
    assert!(
        error.contains("simulated car") && error.contains("delete"),
        "{error}"
    );
}

#[test]
fn a_damaged_copy_of_a_snapshot_is_reported_with_the_undo_that_used_the_other() {
    let garage = Garage::new("one-copy");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    let done = garage.open().apply(&plan.plan, &mut yes).unwrap();
    let copy = garage.0.join(format!("first/{}.snapshot", done.snapshot));
    std::fs::write(copy, "damaged").unwrap();
    let back = garage.open().undo(&mut yes).unwrap();
    let told = back.notes.iter().any(|note| note.contains("damaged"));
    assert!(told, "{:?}", back.notes);
}

#[test]
fn after_an_unclear_answer_nothing_more_is_sent() {
    // Silence, an answer without its last byte, and an adapter that ran full.
    for reply in ["NO DATA", "652 03 6E 23", "BUFFER FULL"] {
        for command in ["2703", WRITE_LIGHT] {
            let garage = Garage::new("unclear");
            let plan = garage.open().plan("bsi", &light("on")).unwrap();
            let (memory, log) = (garage.memory(), Log::default());
            let seen = log.clone();
            let links = move || {
                let mut car = Simulator::with_memory(Some(memory.clone()))?.parked();
                car.log_into(seen.clone());
                car.answer(command, reply);
                Ok(Box::new(car) as Box<dyn ChangeTransport>)
            };
            let mut shop =
                Workshop::with_links(garage.config(), &garage.0, Box::new(links)).unwrap();
            shop.apply(&plan.plan, &mut yes).unwrap_err();
            let sent = log.lock().unwrap();
            assert_eq!(sent.last().unwrap(), command, "{reply}");
        }
    }
}

const DOORS: u16 = 0x2353;

/// The answer to the write was lost, and then the zone got a value that is neither old nor new.
fn third_value(garage: &Garage) -> String {
    let driver = change(DOORS, "selective_unlocking", "driver");
    let plan = garage.open().plan("bsi", &driver).unwrap();
    let (mut shop, _) = garage.spoiled(|car| car.hang("2E235301"));
    shop.apply(&plan.plan, &mut yes).unwrap_err();
    let memory = std::fs::read_to_string(garage.memory()).unwrap();
    let front = memory.replace("\"01\"", "\"02\"");
    assert_ne!(memory, front);
    std::fs::write(garage.memory(), front).unwrap();
    plan.snapshot
}

#[test]
fn a_zone_with_a_third_value_is_closed_by_a_person_and_can_then_be_restored() {
    let garage = Garage::new("third-value");
    let snapshot = third_value(&garage);
    let mut shop = garage.open();
    let word = "close zone 2353 as unknown";
    assert!(shop.close_unknown(word).is_err(), "nobody has looked yet");
    let error = shop
        .recover(&BTreeSet::new(), "recover zone 2353")
        .unwrap_err();
    assert!(error.contains("neither") && error.contains(word), "{error}");
    assert!(shop.close_unknown("yes").is_err());
    shop.close_unknown(word).unwrap();
    assert!(shop.open_change().unwrap().is_none());
    let done = shop.restore(&snapshot, &mut |_| {}, &mut yes).unwrap();
    assert_eq!(done.applied.len(), 1, "{:?}", done.stopped);
    assert_eq!(garage.holds("bsi", "2353"), "00");
}

#[test]
fn recover_does_not_blame_zones_that_the_snapshot_never_held() {
    let garage = Garage::new("more-zones");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    let (mut shop, _) = garage.spoiled(|car| car.hang(WRITE_LIGHT));
    shop.apply(&plan.plan, &mut yes).unwrap_err();
    drop(shop);
    let config = Config {
        zones_dir: Some(common::fixtures()),
        ..garage.config()
    };
    let mut shop = Workshop::open(config, &garage.0).unwrap();
    let settled = recover(&mut shop).unwrap();
    assert_eq!(settled.state, "verified");
    assert!(settled.text.contains("not compared"), "{}", settled.text);
}

/// The zone of the light with five bytes, the last of them this one.
fn long_light(last: &str) -> String {
    format!("652 10 08 62 23 27 00 00 00\r652 21 00 {last} 00 00 00 00 00")
}

#[test]
fn a_zone_of_another_length_is_not_put_back() {
    let garage = Garage::new("other-length");
    let answering = |last: &'static str| {
        let memory = garage.memory();
        let links = move || {
            let mut car = Simulator::with_memory(Some(memory.clone()))?.parked();
            car.answer("222327", &long_light(last));
            Ok(Box::new(car) as Box<dyn ChangeTransport>)
        };
        Workshop::with_links(garage.config(), &garage.0, Box::new(links)).unwrap()
    };
    let speed = change(0x237A, "auto_lock_speed", "30");
    let snapshot = answering("00").plan("bsi", &speed).unwrap().snapshot;
    let done = answering("01")
        .restore(&snapshot, &mut |_| {}, &mut yes)
        .unwrap();
    assert!(done.plans.is_empty());
    let left = done.not_planned.iter().find(|left| left.zone == "2327");
    let reason = &left.unwrap().reason;
    assert!(reason.contains("another length"), "{reason}");
}

#[test]
fn a_restore_gives_plans_that_exist_and_asks_for_the_new_value() {
    let garage = Garage::new("restore-plans");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    garage.open().apply(&plan.plan, &mut yes).unwrap();
    let mut shop = garage.open();
    let mut phrases = Vec::new();
    let mut nobody = |plan: &PlanView| {
        phrases.push(plan.phrase.clone());
        None
    };
    let done = shop
        .restore(&plan.snapshot, &mut |_| {}, &mut nobody)
        .unwrap();
    assert_eq!(phrases, ["change zone 2327 to 00"]);
    assert_eq!(shop.show(&done.plans[0].plan).unwrap().new_bytes, "00");
    shop.apply(&done.plans[0].plan, &mut yes).unwrap();
    assert_eq!(garage.holds("bsi", "2327"), "00");
}

/// What happened to each attempt, from the log.
fn logged_outcomes(garage: &Garage) -> Vec<String> {
    let log = all_text(&garage.0, "attempts.jsonl");
    let outcome = |line: &str| {
        let line: serde_json::Value = serde_json::from_str(line).unwrap();
        format!("{} {}", line["action"], line["outcome"]).replace('"', "")
    };
    log.lines().map(outcome).collect()
}

#[test]
fn an_attempt_that_fails_while_the_unit_is_opened_is_in_the_log() {
    let garage = Garage::new("attempts");
    let plan = garage.open().plan("bsi", &light("on")).unwrap();
    let (mut shop, _) = garage.spoiled(|car| car.answer("22F080", "NO DATA"));
    shop.apply(&plan.plan, &mut yes).unwrap_err();
    assert_eq!(
        logged_outcomes(&garage),
        ["apply started", "apply refused before anything was sent"]
    );
}
