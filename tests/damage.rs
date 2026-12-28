//! Anything can come from an adapter, and anybody can edit a file. Whatever it is, the program ends
//! with a result or a reason and never with a crash. The cases look random and are the same in every
//! run.

mod common;

use argamak::car::{
    code_of_frame, decode_codes, decode_module_codes, info, match_reply, parse_reply, readiness,
    sensor, test_results,
};
use argamak::change::Workshop;
use argamak::common::Source;
use argamak::knowledge::Profile;
use argamak::knowledge::definitions::{
    data_looks_like_identity, has_identity_word, parse_zone_file,
};
use argamak::link::sim::Simulator;
use argamak::link::{ChangeTransport, Line, Transport};
use argamak::read::{self, About};
use argamak::store::Store;
use argamak::store::backup::load_backup;
use common::{Dice, config, fixtures, psa, scratch};
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::time::Duration;

// ---- what an adapter says --------------------------------------------------------

/// An adapter that takes its settings and answers requests with damaged replies.
struct Noisy {
    dice: Dice,
    /// The identifier whose answers it was told to let through.
    filter: String,
    /// What a unit that is asked by an address byte puts in front of every frame.
    front: &'static [u8],
    output: VecDeque<Vec<u8>>,
}

impl Noisy {
    fn new(seed: u64) -> Box<Noisy> {
        Box::new(Noisy {
            dice: Dice::new(seed),
            filter: "7E8".into(),
            front: &[],
            output: VecDeque::new(),
        })
    }

    fn reply(&mut self, line: &str) -> Vec<u8> {
        if let Some(filter) = line.strip_prefix("ATCRA ") {
            self.filter = filter.to_owned();
        }
        if line.starts_with("ATCEA") {
            self.front = if line == "ATCEA" { &[] } else { &[0xF1] };
        }
        let front = self.front;
        let dice = &mut self.dice;
        let whole = match line {
            "ATZ" => "\r\rELM327 v1.5\r\r>".to_owned(),
            "ATRV" => "12.6V\r\r>".to_owned(),
            _ if line.starts_with("AT") => "OK\r\r>".to_owned(),
            _ => {
                let word = dice.pick(&["NO DATA", "STOPPED", "BUFFER FULL", "<DATA ERROR", ""]);
                let id = match dice.chance(85) {
                    true => &self.filter,
                    false => dice.pick(&["7E8", "7E9", "652", "1F 40 2E 80", "7E"]),
                };
                match dice.below(12) {
                    0 => format!("{word}\r\r>"),
                    1 => format!("{id} 03 7F {} 78\r{word}\r>", &line[..2]),
                    2 => format!("{}\r{word}\r>", frames(dice, id, front, line)),
                    _ => format!("{}\r\r>", frames(dice, id, front, line)),
                }
            }
        };
        // The settings must be taken most of the time, or no test would get to the car.
        let often = if line.starts_with("AT") { 1 } else { 25 };
        match dice.chance(often) {
            true => dice.damaged(whole.as_bytes()),
            false => whole.into_bytes(),
        }
    }
}

/// An answer of any length that begins as the answer to `line` has to.
fn frames(dice: &mut Dice, id: &str, front: &[u8], line: &str) -> String {
    let digits: Vec<u8> = (0..line.len() / 2)
        .filter_map(|i| u8::from_str_radix(line.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let mut message = digits;
    message[0] = message[0].wrapping_add(0x40);
    match line {
        "0100" | "0120" | "0140" => message.extend([0xFF, 0xFF, 0xFF, 0xFF]),
        "03" | "07" | "0A" => message.extend([2, 0x01, 0x71, 0x04, 0x20]),
        _ if line.starts_with("01") => message.extend(&dice.bytes(1)),
        _ => message.extend(dice.bytes(30)),
    }
    let hex = |bytes: &[u8]| -> String {
        let bytes = front.iter().chain(bytes);
        bytes.map(|b| format!(" {b:02X}")).collect()
    };
    // Without the byte that says what kind of frame it is.
    let most = 7 - front.len();
    if message.len() <= most {
        message.insert(0, message.len() as u8);
        message.resize(most + 1, 0);
        return format!("{id}{}", hex(&message));
    }
    let (first, rest) = message.split_at(most - 1);
    let length = [0x10, message.len() as u8];
    let mut text = format!("{id}{}", hex(&[&length, first].concat()));
    for (index, chunk) in rest.chunks(most).enumerate() {
        let number = 0x20 | ((index as u8 + 1) % 16);
        text += &format!("\r{id}{}", hex(&[&[number], chunk].concat()));
    }
    text
}

impl Transport for Noisy {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        if self.dice.below(400) == 0 {
            return Err(io::Error::other("gone"));
        }
        let reply = self.reply(line.text());
        self.output.extend(reply.chunks(9).map(<[u8]>::to_vec));
        Ok(())
    }
    fn receive(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
        Ok(self.output.pop_front())
    }
    fn source(&self) -> Source {
        Source::Vehicle
    }
}

#[test]
fn a_reply_of_any_kind_ends_in_an_answer_or_an_error() {
    let mut dice = Dice::new(1);
    for _ in 0..20_000 {
        let whole = frames(&mut dice, "7E8", &[], "22F190");
        let text = match dice.chance(80) {
            true => dice.damaged(whole.as_bytes()),
            false => dice.bytes(60),
        };
        let text = String::from_utf8_lossy(&text);
        let extended = dice.chance(30);
        let sent = dice.bytes(4);
        for (_, messages) in parse_reply(&text, extended).into_iter().flatten() {
            let _ = messages.map(|messages| match_reply(&sent, messages));
        }
        let message = dice.bytes(12);
        let _ = decode_codes(&message);
        let _ = decode_module_codes(&message);
        let _ = readiness(&message);
        let _ = code_of_frame(&message);
        let _ = test_results(message.first().copied().unwrap_or_default(), &message);
        let _ = info(dice.next() as u8 % 16, &message);
        let _ = match_reply(&sent, vec![message.clone()]);
        let name = dice.pick(&["rpm", "maf", "intake_map", "coolant_temp"]);
        let range = dice.next() as u8;
        let _ = sensor(name).unwrap().decode(&message, range);
        let _ = data_looks_like_identity(&message);
        let _ = has_identity_word(&text);
    }
}

#[test]
fn every_way_to_read_survives_a_noisy_adapter() {
    let (psa, volvo) = (psa(), config("volvo-spa", None));
    let bmw = config("bmw-fg", None);
    let dir = scratch("noisy");
    let (mut answered, mut finished, mut identified) = (0, 0, 0);
    for seed in 0..150 {
        let car = || Noisy::new(seed) as Box<dyn Transport>;
        answered += usize::from(read::status(&psa, car()).is_ok_and(|s| s.car_answers));
        let _ = read::faults(&psa, car());
        let _ = read::live(&psa, car(), &[], 2);
        for module in ["bsi", "ivi"] {
            let _ = read::identify(&psa, car(), module, true);
            let _ = common::read_zones(&psa, car(), module, None);
            let _ = read::save_backup(&psa, car(), module, &dir);
        }
        let _ = read::module_faults(&psa, car(), "abs");
        let _ = read::identify(&volvo, car(), "cem", false);
        let _ = read::module_faults(&bmw, car(), "dsc");
        identified += usize::from(read::identify(&bmw, car(), "engine", true).is_ok());
        let modules = ["bsi".to_owned(), "abs".to_owned()];
        let _ = read::test_report(&psa, About::default(), &modules, &mut || Ok(car()));
        let full = read::full_read(&psa, &modules, &mut || Ok(car()), &mut |_| Ok(()));
        finished += usize::from(full.is_ok_and(|full| full.finished && full.live.data.is_some()));
    }
    assert!(
        answered > 20,
        "the noise lets something through: {answered}"
    );
    assert!(finished > 5, "and so for a full reading: {finished}");
    assert!(identified > 20, "and behind an address: {identified}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_change_survives_a_unit_that_answers_nonsense() {
    let mut dice = Dice::new(3);
    let commands = [
        "22F080", "22F18C", "222327", "1902 09", "010C", "010D", "ATRV", "1003", "2703",
        "2E232701", "1001",
    ];
    for round in 0..12 {
        let dir = scratch(&format!("nonsense-{round}"));
        let command = commands[dice.below(commands.len())].replace(' ', "");
        let whole = frames(
            &mut dice,
            "652",
            &[],
            &format!("{:0<6}", command.replace("AT", "00")),
        );
        let reply = String::from_utf8_lossy(&dice.damaged(whole.as_bytes())).into_owned();
        let links = move || {
            let mut car = Simulator::new().parked();
            car.answer(&command, &reply);
            Ok(Box::new(car) as Box<dyn ChangeTransport>)
        };
        let mut shop = Workshop::with_links(psa(), &dir, Box::new(links)).unwrap();
        let change = argamak::change::Change {
            zone: 0x2327,
            field: "welcome_light".into(),
            choice: "on".into(),
        };
        if let Ok(view) = shop.plan("bsi", &change) {
            let _ = shop.apply(&view.plan, &mut |plan| Some(plan.phrase.clone()));
        }
        let _ = shop.open_change();
        drop(shop);
        let _ = std::fs::remove_dir_all(dir);
    }
}

// ---- files that somebody edited -------------------------------------------------------

/// Everything that can be asked of a family file that loads.
fn use_profile(text: &str, dice: &mut Dice) -> bool {
    let Ok(profile) = toml::from_str::<Profile>(text) else {
        return false;
    };
    let _ = (profile.unverified_note(), profile.module("bsi").is_ok());
    for module in &profile.modules {
        let _ = (module.variant_of(&dice.bytes(24)), module.variant_names());
        for variant in &module.variants {
            let _ = variant.marks();
            for setting in &variant.settings {
                let _ = (setting.field(), setting.choice_names());
            }
        }
    }
    let _ = serde_json::to_string(&profile);
    true
}

#[test]
fn a_damaged_family_file_is_refused_or_harmless() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("knowledge");
    let mut dice = Dice::new(4);
    let mut loaded = 0;
    for file in ["psa/aee2010.toml", "volvo/spa.toml", "generic/obd.toml"] {
        let whole = std::fs::read(root.join(file)).unwrap();
        for _ in 0..400 {
            let damaged = dice.damaged(&whole);
            loaded += usize::from(use_profile(&String::from_utf8_lossy(&damaged), &mut dice));
        }
    }
    assert!(loaded > 50, "{loaded}");
}

#[test]
fn a_damaged_definition_file_is_refused_or_harmless() {
    let mut dice = Dice::new(5);
    let mut decoded = 0;
    for file in ["BSI2010.json", "IVI.json", "NAC.json", "RCC.json"] {
        let whole = std::fs::read(fixtures().join(file)).unwrap();
        for _ in 0..1500 {
            let damaged = dice.damaged(&whole);
            let Ok(file) = parse_zone_file(&String::from_utf8_lossy(&damaged)) else {
                continue;
            };
            for (&id, zone) in &file.zones {
                decoded += zone.decode(&dice.bytes(20)).len();
                let _ = zone.looks_like_identity(id);
            }
        }
    }
    assert!(decoded > 1000, "{decoded}");
}

#[test]
fn a_damaged_backup_is_refused_or_harmless() {
    let dir = scratch("damaged-backup");
    let written = read::save_backup(&psa(), Box::new(Simulator::new()), "bsi", &dir).unwrap();
    let whole = std::fs::read(&written.file).unwrap();
    let copy = dir.join("damaged.json");
    let mut dice = Dice::new(6);
    let mut loaded = 0;
    for _ in 0..1500 {
        std::fs::write(&copy, dice.damaged(&whole)).unwrap();
        loaded += usize::from(load_backup(&copy).is_ok());
        let _ = read::diff(&written.file, &copy, Some(&fixtures()));
        let _ = read::diff(&copy, &written.file, None);
    }
    assert!(loaded > 50, "{loaded}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The files of a store after one change was planned and applied.
fn used_store(dir: &Path) -> String {
    let links = || Ok(Box::new(Simulator::new().parked()) as Box<dyn ChangeTransport>);
    let mut shop = Workshop::with_links(psa(), dir, Box::new(links)).unwrap();
    let change = argamak::change::Change {
        zone: 0x2327,
        field: "welcome_light".into(),
        choice: "on".into(),
    };
    let plan = shop.plan("bsi", &change).unwrap().plan;
    let mut yes = |plan: &argamak::change::PlanView| Some(plan.phrase.clone());
    shop.apply(&plan, &mut yes).unwrap();
    plan
}

#[test]
fn a_damaged_store_is_refused_or_harmless() {
    let dir = scratch("damaged-store");
    let plan = used_store(&dir);
    let (first, second) = (dir.join("first"), dir.join("second"));
    let snapshot = std::fs::read_dir(&first).unwrap().flatten();
    let snapshot = snapshot.map(|entry| entry.file_name().into_string().unwrap());
    let snapshot = snapshot
        .into_iter()
        .find(|n| n.ends_with(".snapshot"))
        .unwrap();
    let files = [
        first.join("journal.log"),
        second.join("journal.log"),
        first.join(&snapshot),
        second.join(&snapshot),
        first.join("plans").join(format!("{plan}.plan")),
    ];
    let whole = files.each_ref().map(|file| std::fs::read(file).unwrap());
    let mut dice = Dice::new(7);
    for _ in 0..60 {
        for (file, whole) in files.iter().zip(&whole) {
            let damaged = dice.chance(40);
            let bytes = if damaged {
                dice.damaged(whole)
            } else {
                whole.clone()
            };
            std::fs::write(file, bytes).unwrap();
        }
        let Ok(store) = Store::open(&first, &second) else {
            continue;
        };
        let _ = (store.entries().is_ok(), store.list().is_ok());
        let _ = store
            .load(snapshot.trim_end_matches(".snapshot"), true)
            .is_ok();
        let loaded = store.load_plan(&plan);
        drop(store);
        let links = || Ok(Box::new(Simulator::new().parked()) as Box<dyn ChangeTransport>);
        let mut shop = Workshop::with_links(psa(), &dir, Box::new(links)).unwrap();
        if loaded.is_ok() && dice.chance(20) {
            let _ = shop.show(&plan);
            let _ = shop.apply(&plan, &mut |plan| Some(plan.phrase.clone()));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_damaged_memory_of_the_simulated_car_is_refused_or_harmless() {
    let dir = scratch("damaged-memory");
    let file = dir.join("simulator.json");
    let whole = br#"{"bsi": {"2327": "01", "DBA2": "00 00 30 39"}, "ivi": {"2124": "80"}}"#;
    let mut dice = Dice::new(8);
    for _ in 0..1000 {
        std::fs::write(&file, dice.damaged(whole)).unwrap();
        if let Ok(car) = Simulator::with_memory(Some(file.clone())) {
            let _ = read::faults(&psa(), Box::new(car));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}
