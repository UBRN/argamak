//! Answers that contradict themselves or lost something on the way. What is left of them must never
//! pass for "no codes" or for a value, on any kind of unit.

mod common;

use argamak::car::{Config, Elm, ElmError, Request};
use argamak::knowledge::CanId;
use argamak::link::Transport;
use argamak::link::sim::Simulator;
use argamak::read::{self, ModuleFaults};
use common::{car, config, logged, psa, sent_after, times};

/// A safety module and an ordinary one of an Opel, and two units of an Audi: one that answers like a
/// standard one.
const MODULES: [(&str, &str, &str); 4] = [
    ("psa-aee2010", "airbag", "644"),
    ("psa-aee2010", "bsi", "652"),
    ("audi-mqb", "engine", "7E8"),
    ("audi-mqb", "steering", "77C"),
];

const LIST: &str = "190209";

/// The answer to one request the way an adapter prints it; `filler` is what the unit fills its frames
/// with, if it does.
fn frames(id: &str, message: &[u8], filler: Option<u8>) -> String {
    let line = |start: &[u8], data: &[u8]| {
        let mut bytes = [start, data].concat();
        if let Some(filler) = filler {
            bytes.resize(8, filler);
        }
        let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
        format!("{id} {}", pairs.join(" "))
    };
    if message.len() <= 7 {
        return line(&[message.len() as u8], message);
    }
    let mut lines = vec![line(&[0x10, message.len() as u8], &message[..6])];
    for (at, part) in message[6..].chunks(7).enumerate() {
        lines.push(line(&[0x20 | (at as u8 + 1)], part));
    }
    lines.join("\r")
}

/// What one module gave, as far as it is said to be whole: every code with its status.
fn whole(found: Result<ModuleFaults, String>) -> Option<Vec<String>> {
    let found = found.ok().filter(|found| found.ok)?;
    let codes = found.codes.expect("a whole list");
    let codes = codes.iter().map(|c| format!("{} {}", c.code, c.status));
    Some(codes.collect())
}

fn codes_of(profile: &str, module: &str, misbehave: &[(&str, &str)]) -> ModuleFaults {
    read::module_faults(&config(profile, None), car(misbehave), module).unwrap()
}

// ---- a list that contradicts itself ------------------------------------------------------

/// Asked for are the status bits 01 and 08. A unit should give only records that have one of them.
#[test]
fn a_record_is_left_out_only_when_the_unit_can_mean_it() {
    // the bits the unit supports, the status of its only record; whether the list is whole, how many
    // codes it shows, and whether one is counted as left out
    let cases = [
        // more status bits than asked for are an honest answer
        (0xFF, 0x2F, true, 1, false),
        (0x09, 0x08, true, 1, false),
        // also when the unit names only the bits it was asked for
        (0x09, 0x2F, true, 1, false),
        // the unit gives everything it has, whatever it was asked for
        (0xFF, 0x50, true, 0, true),
        (0x7F, 0x00, true, 0, true),
        // the unit says it has no such bits, so the status or the list is wrong
        (0x09, 0x50, false, 0, false),
        (0x2F, 0x50, false, 0, false),
        // without 01 or 08 it cannot say "none", and what it gives is still shown
        (0x08, 0x08, false, 1, false),
        (0x08, 0x01, false, 1, false),
        (0x08, 0x50, false, 0, false),
    ];
    for (profile, module, rx) in MODULES {
        for (supported, status, ok, shown, left_out) in cases {
            let message = [0x59, 0x02, supported, 0x90, 0x03, 0x55, status];
            let reply = frames(rx, &message, Some(0x00));
            let found = codes_of(profile, module, &[(LIST, &reply)]);
            let what = format!("{module} {supported:02X} {status:02X}: {:?}", found.reason);
            assert_eq!(found.ok, ok, "{what}");
            let codes = found.codes.as_ref().map(Vec::len);
            let expected = (ok || shown > 0).then_some(shown);
            assert_eq!(codes, expected, "{what}");
            assert_eq!(found.reason.is_none(), ok, "{what}");
            let counted = found.notes.iter().any(|n| n.contains("left out: 1"));
            assert_eq!(counted, left_out, "{what}");
        }
        // One bad record does not hide a good one.
        let message = [
            0x59, 0x02, 0x09, 0x90, 0x03, 0x55, 0x50, 0x90, 0x04, 0x11, 0x08,
        ];
        let reply = frames(rx, &message, Some(0x00));
        let found = codes_of(profile, module, &[(LIST, &reply)]);
        assert!(!found.ok && found.codes.unwrap()[0].code == "B1004-11");
    }
}

// ---- characters lost on the way --------------------------------------------------------------

/// Every way to lose one run of characters from a reply.
fn cuts(text: &str) -> impl Iterator<Item = String> {
    (1..=30.min(text.len())).flat_map(move |length| {
        (0..=text.len() - length)
            .map(move |start| format!("{}{}", &text[..start], &text[start + length..]))
    })
}

/// What `check` finds wrong with any of the cuts. Thousands of readings, so the processors share them.
fn wrong_after_cuts(text: &str, check: impl Fn(&str) -> Option<String> + Sync) -> Vec<String> {
    let cuts: Vec<String> = cuts(text).collect();
    let check = &check;
    std::thread::scope(|all| {
        let parts: Vec<_> = cuts
            .chunks(cuts.len().div_ceil(8))
            .map(|part| all.spawn(move || part.iter().filter_map(|cut| check(cut)).collect()))
            .collect();
        let wrong = parts.into_iter().map(|part| part.join().unwrap());
        wrong.collect::<Vec<Vec<String>>>().concat()
    })
}

/// The first answer is damaged, a second one is not.
fn damaged_once(command: &str, first: &str, whole: &str) -> Box<Simulator> {
    let mut car = car(&[(command, whole)]);
    car.answer_first(command, first);
    car
}

const FILLERS: [u8; 2] = [0x00, 0xAA];

#[test]
fn lost_characters_never_change_the_codes_of_a_module() {
    let messages: [&[u8]; 4] = [
        &[0x59, 0x02, 0xFF],
        &[
            0x59, 0x02, 0xFF, 0x90, 0x03, 0x55, 0x08, 0x90, 0x04, 0x11, 0x09,
        ],
        // two bytes, and the last status alone, in the last frame
        &[
            0x59, 0x02, 0xFF, 0x90, 0x03, 0x55, 0x2F, 0x90, 0x04, 0x11, 0x09, 0xC1, 0x00, 0x00,
            0x08,
        ],
        &[
            0x59, 0x02, 0x7F, 0x45, 0x45, 0x49, 0x50, 0x45, 0x45, 0x4A, 0x08, 0x90, 0x04, 0x11,
            0x09, 0xC1, 0x00, 0x00, 0x08, 0xC1, 0x01, 0x00, 0x08, 0xC1, 0x02, 0x00, 0x08,
        ],
    ];
    let mut wrong = Vec::new();
    for (profile, module, rx) in MODULES {
        let config = config(profile, None);
        for message in messages {
            for filler in FILLERS {
                let text = frames(rx, message, Some(filler));
                let truth = whole(read::module_faults(&config, car(&[(LIST, &text)]), module));
                assert!(truth.is_some());
                wrong.extend(wrong_after_cuts(&text, |cut| {
                    let car = damaged_once(LIST, cut, &text);
                    let found = whole(read::module_faults(&config, car, module));
                    (found.is_some() && found != truth)
                        .then(|| format!("{module} {cut:?}: {found:?}"))
                }));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong, {}", wrong.len(), wrong[0]);
}

/// The bytes of one identifier of a module, if it gave them.
fn identifier(config: &Config, module: &str, id: &str, car: Box<Simulator>) -> Option<String> {
    let found = read::identify(config, car, module, true).ok()?;
    let found = found.identifiers.into_iter().find(|one| one.id == id)?;
    found.raw
}

#[test]
fn lost_characters_never_change_a_value_of_a_module() {
    let cases: [(&str, &str, &str, &str); 4] = [
        ("volvo-spa", "cem", "F120", "1F 40 2E 80"),
        ("volvo-spa", "cem", "F120", "1F402E80"),
        ("psa-aee2010", "bsi", "F080", "652"),
        ("audi-mqb", "engine", "F187", "7E8"),
    ];
    let mut wrong = Vec::new();
    for (profile, module, id, rx) in cases {
        let config = config(profile, None);
        let request = format!("22{id}");
        let did = u16::from_str_radix(id, 16).unwrap().to_be_bytes();
        for data in [&[0x41][..], b"12345678 AB"] {
            let message = [&[0x62], &did[..], data].concat();
            for filler in FILLERS {
                let text = frames(rx, &message, Some(filler));
                let truth = identifier(&config, module, id, car(&[(&request, &text)]));
                assert!(truth.is_some());
                wrong.extend(wrong_after_cuts(&text, |cut| {
                    let car = damaged_once(&request, cut, &text);
                    let found = identifier(&config, module, id, car);
                    (found.is_some() && found != truth)
                        .then(|| format!("{module} {cut:?}: {found:?}"))
                }));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong, {}", wrong.len(), wrong[0]);
}

#[test]
fn lost_characters_never_change_a_standard_answer() {
    let mut wrong = Vec::new();
    for (request, message) in [
        (Request::current_data(0x0C), &[0x41, 0x0C, 0x1A, 0xF8][..]),
        (Request::freeze_frame(0x02), &[0x42, 0x02, 0x00, 0x01, 0x71]),
    ] {
        let command: String = request.bytes().iter().map(|b| format!("{b:02X}")).collect();
        for filler in FILLERS {
            let text = frames("7E8", message, Some(filler));
            for cut in cuts(&text) {
                let (mut elm, _) = Elm::start(damaged_once(&command, &cut, &text)).unwrap();
                // As in every operation, the first question comes before.
                elm.request(&Request::current_data(0x00)).unwrap();
                for (id, answer) in elm.request(&request).unwrap_or_default() {
                    if answer.as_ref().is_ok_and(|answer| answer != message) {
                        wrong.push(format!("{id} {cut:?}: {answer:02X?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong, {}", wrong.len(), wrong[0]);
}

#[test]
fn lost_characters_never_change_a_standard_list() {
    let config = psa();
    let mut wrong = Vec::new();
    for message in [
        &[0x43, 0x00][..],
        &[0x43, 0x01, 0x01, 0x71],
        &[0x43, 0x03, 0x01, 0x71, 0x04, 0x20, 0x03, 0x00],
    ] {
        for filler in FILLERS {
            let text = frames("7E8", message, Some(filler));
            let truth = argamak::car::decode_codes(message).unwrap();
            wrong.extend(wrong_after_cuts(&text, |cut| {
                let faults = read::faults(&config, damaged_once("03", cut, &text)).unwrap();
                // Two of three readings are the same and right, unless the damaged one shows a code.
                (faults.stored.ok && faults.stored.codes.as_ref() != Some(&truth))
                    .then(|| format!("{cut:?}: {:?}", faults.stored.codes))
            }));
        }
    }
    assert!(wrong.is_empty(), "{} wrong, {}", wrong.len(), wrong[0]);
}

/// Such a value is asked for twice each time, and a list always is.
#[test]
fn a_module_that_does_not_fill_its_frames_is_read_after_one_more_question() {
    let long = [
        0x59, 0x02, 0xFF, 0x90, 0x03, 0x55, 0x08, 0x90, 0x04, 0x11, 0x09,
    ];
    for (profile, module, rx) in MODULES {
        for (message, count) in [(&long[..3], 0), (&long[..], 2)] {
            let answer = frames(rx, message, None);
            let wait = format!("{}\r{answer}", frames(rx, &[0x7F, 0x19, 0x78], None));
            for reply in [&answer, &wait] {
                let (car, log) = logged(&[(LIST, reply)]);
                let found = read::module_faults(&config(profile, None), car, module);
                let found = whole(found).unwrap_or_else(|| panic!("{module} {reply:?}"));
                assert_eq!(found.len(), count, "{module} {reply:?}");
                assert_eq!(times(&log, LIST), 2, "{module} {reply:?}");
            }
        }
    }
    let mut volvo = Vec::new();
    for id in ["F120", "F12A", "F12E", "F18C"] {
        let did = u16::from_str_radix(id, 16).unwrap().to_be_bytes();
        let message = [&[0x62], &did[..], b"12345678 AB"].concat();
        volvo.push((format!("22{id}"), frames("1F 40 2E 80", &message, None)));
    }
    let volvo: Vec<(&str, &str)> = volvo.iter().map(|(a, b)| (&a[..], &b[..])).collect();
    let (car, log) = logged(&volvo);
    let found = read::identify(&config("volvo-spa", None), car, "cem", true).unwrap();
    assert!(found.complete);
    let asked = log.lock().unwrap();
    // None of them ends as a frame that was filled would, so once is enough.
    assert_eq!(asked.iter().filter(|c| c.starts_with("22")).count(), 4);
}

/// Seen on many cars: a message of one frame is cut to its length, and the last frame of a long one
/// is filled. One does not say anything about the other.
#[test]
fn a_unit_that_fills_only_long_answers_is_read() {
    let mixed = |id: &str, message: &[u8]| {
        let filler = (message.len() > 7).then_some(0xFF);
        frames(id, message, filler)
    };
    let one = [
        ("0100", mixed("7E8", &[0x41, 0x00, 0x9E, 0x3E, 0x80, 0x01])),
        (
            "03",
            mixed("7E8", &[0x43, 0x03, 0x01, 0x71, 0x04, 0x20, 0x03, 0x00]),
        ),
        ("07", mixed("7E8", &[0x47, 0x01, 0x01, 0x71])),
        ("0A", mixed("7E8", &[0x4A, 0x00])),
    ];
    let one = one.each_ref().map(|(ask, answer)| (*ask, &answer[..]));
    let (car, log) = logged(&one);
    let faults = read::faults(&psa(), car).unwrap();
    for (list, count) in [
        (faults.stored, 3),
        (faults.pending, 1),
        (faults.permanent, 0),
    ] {
        assert_eq!(list.codes.map(|codes| codes.len()), Some(count));
        assert!(list.ok, "{:?}", list.reason);
    }
    assert_eq!(
        ["0100", "03", "07", "0A"].map(|c| times(&log, c)),
        [2, 2, 2, 2]
    );

    // The long answer comes first, so nothing is known about short ones yet.
    for (profile, id, rx) in [
        ("volvo-spa", "cem", "1F 40 2E 80"),
        ("audi-mqb", "engine", "7E8"),
    ] {
        let config = config(profile, None);
        let dids = config.profile.module(id).unwrap().identify.clone();
        let answers: Vec<(String, String)> = dids
            .iter()
            .enumerate()
            .map(|(at, did)| {
                let data = [&b"12345678 AB"[..], b"A", b"AB", b"ABC"][at.min(3)];
                let message = [&[0x62], &did.to_be_bytes()[..], data].concat();
                (format!("22{did:04X}"), mixed(rx, &message))
            })
            .collect();
        let answers: Vec<(&str, &str)> = answers.iter().map(|(a, b)| (&a[..], &b[..])).collect();
        let (car, log) = logged(&answers);
        let found = read::identify(&config, car, id, true).unwrap();
        assert!(found.complete, "{id}");
        let asked = log
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("22"))
            .count();
        assert_eq!(asked, dids.len(), "{id}: none ends in filler");
    }
}

/// Not seen in any recording of one car, and possible all the same. A cut frame that ends in what the unit
/// fills with would look like a damaged one.
#[test]
fn a_unit_that_fills_some_short_answers_is_asked_again_for_each_other() {
    let zones = [
        ("22A001", "652 04 62 A0 01 01"),
        ("22A002", "652 04 62 A0 02 02 00 00 00"),
        ("22A003", "652 04 62 A0 03 2D"),
        ("22A004", "652 06 62 A0 04 05 01 2C"),
    ];
    let (car, log) = logged(&zones);
    let read = common::read_zones(&psa(), car, "bsi", None).unwrap();
    assert!(read.zones[..4].iter().all(|zone| zone.ok));
    let asked = zones.map(|(command, _)| times(&log, command));
    // Only the last one ends in a digit that filler ends in.
    assert_eq!(asked, [1, 1, 1, 2]);
}

// ---- a second answer that comes later -----------------------------------------------------------

const NOTHING_STORED: &str = "7E8 02 43 00 00 00 00 00 00";
const ONE_STORED: &str = "7E8 04 43 01 01 71 00 00 00";

/// The car says "no codes", and then something else, wherever the program is by then.
#[test]
fn a_later_answer_takes_no_codes_back() {
    let with_next = format!("{ONE_STORED}\r7E8 02 47 00 00 00 00 00 00");
    let behind = format!("{NOTHING_STORED}\r\r>{ONE_STORED}");
    let of_another = "7E9 04 43 01 01 71 00 00 00\r7E8 02 47 00 00 00 00 00 00";
    for late in [
        &[("03", NOTHING_STORED), ("07", &with_next[..])][..],
        &[("03", &behind)],
        &[("03", NOTHING_STORED), ("07", of_another)],
    ] {
        let faults = read::faults(&psa(), car(late)).unwrap();
        assert!(
            !faults.stored.ok && faults.stored.codes.is_none(),
            "{late:?}"
        );
        assert!(faults.stored.reason.is_some());
    }
    // Behind the last question nothing more is asked.
    let last = "7E8 02 4A 00 00 00 00 00 00\r\r>7E8 04 4A 01 01 71 00 00 00";
    let faults = read::faults(&psa(), car(&[("0A", last)])).unwrap();
    assert!(!faults.permanent.ok && faults.permanent.codes.is_none());
    assert_eq!(faults.permanent.seen_once, ["P0171"]);
    // There was no second round, so nothing is sure.
    assert!(!faults.stored.ok && !faults.pending.ok);
}

#[test]
fn a_later_answer_takes_the_list_of_a_module_back() {
    for (profile, module, rx) in MODULES {
        let none = frames(rx, &[0x59, 0x02, 0xFF], Some(0x00));
        let one = frames(rx, &[0x59, 0x02, 0xFF, 0x90, 0x03, 0x55, 0x08], None);
        let config = config(profile, None);
        // Nothing is asked after the list, so it is seen only by looking once more.
        let behind = format!("{none}\r\r>{one}");
        let found = read::module_faults(&config, car(&[(LIST, &behind)]), module);
        assert!(whole(found).is_none(), "{module}: behind the prompt");
    }
    // The body computer left its session, and the second list comes with the answer to that.
    let mut late = car(&[
        (LIST, "652 03 59 02 FF 00 00 00 00"),
        (
            "1001",
            "652 07 59 02 FF 90 03 55 08\r652 06 50 01 00 32 01 F4 00",
        ),
    ]);
    late.answer_first(LIST, "652 03 7F 19 7F 00 00 00 00");
    let found = read::module_faults(&common::with_session(psa(), "bsi"), late, "bsi");
    assert!(
        whole(found).is_none(),
        "with the answer to the next request"
    );
}

#[test]
fn a_later_answer_takes_a_value_back() {
    let volvo = config("volvo-spa", None);
    let late = "1F 40 2E 80 04 62 F1 20 42 00 00 00\r1F 40 2E 80 04 62 F1 2A 41 00 00 00";
    let first = ("22F120", "1F 40 2E 80 04 62 F1 20 41 00 00 00");
    let found = read::identify(&volvo, car(&[first, ("22F12A", late)]), "cem", true).unwrap();
    assert!(!found.identifiers[0].ok, "{:?}", found.identifiers[0].raw);
    assert!(found.identifiers[0].reason.is_some() && !found.complete);

    // A zone, by the reading of zones and by a backup.
    let first = ("22A001", "652 04 62 A0 01 01 00 00 00");
    let late = "652 04 62 A0 01 00 00 00 00\r652 04 62 A0 02 02 00 00 00";
    let zones = common::read_zones(&psa(), car(&[first, ("22A002", late)]), "bsi", None).unwrap();
    assert!(!zones.zones[0].ok && zones.zones[0].raw.is_none());
    let dir = common::scratch("late-backup");
    let saved = read::save_backup(&psa(), car(&[first, ("22A002", late)]), "bsi", &dir);
    assert!(saved.is_err(), "it was the only zone");
    std::fs::remove_dir_all(dir).unwrap();

    // The answer to a question that was given up is not about the value before it.
    let slow = "652 03 7F 22 31 00 00 00 00\r652 04 62 A0 03 2D 00 00 00";
    let silent = ("22A002", "NO DATA");
    let zones = common::read_zones(&psa(), car(&[silent, ("22A003", slow)]), "bsi", None).unwrap();
    assert!(zones.zones[0].ok, "{:?}", zones.zones[0].reason);
}

/// An adapter answers a setting with one word. Anything beside it came from the car.
#[test]
fn a_setting_is_not_taken_with_an_answer_of_the_car_in_it() {
    let stray = "7E9 06 41 00 80 00 00 00 00\rOK";
    let (car, log) = logged(&[("ATAT0", stray)]);
    let faults = read::faults(&psa(), car).unwrap();
    assert!(!faults.stored.ok && faults.stored.codes.is_none());
    assert_eq!(sent_after(&log, "ATAT0"), [""; 0]);

    let (car, log) = logged(&[("ATRV", "12.4V\r7E9 06 41 00 80 00 00 00 00")]);
    let status = read::status(&psa(), car).unwrap();
    assert!(status.voltage.is_none() && !status.car_answers);
    assert_eq!(sent_after(&log, "ATRV"), [""; 0]);
}

// ---- busy, and an answer all the same --------------------------------------------------------------

#[test]
fn an_answer_right_behind_busy_is_asked_for_again() {
    let busy = "7E8 03 7F 03 21 00 00 00 00";
    let mut car = car(&[("03", ONE_STORED)]);
    car.answer_first("03", &format!("{busy}\r{NOTHING_STORED}"));
    let stored = read::faults(&psa(), car).unwrap().stored;
    assert_eq!(stored.codes, Some(vec!["P0171".to_owned()]));

    for (profile, module, rx) in MODULES {
        let busy = frames(rx, &[0x7F, 0x19, 0x21], Some(0x00));
        let none = frames(rx, &[0x59, 0x02, 0xFF], Some(0x00));
        let one = frames(rx, &[0x59, 0x02, 0xFF, 0x90, 0x03, 0x55, 0x08], None);
        let both = format!("{busy}\r{none}");
        let config = config(profile, None);
        let safety = config.profile.module(module).unwrap().safety;
        let found = read::module_faults(&config, damaged_once(LIST, &both, &one), module);
        // For a safety module "busy" is a refusal like any other, and the end.
        let codes = (!safety).then(|| vec!["B1003-55 08".to_owned()]);
        assert_eq!(whole(found), codes, "{module}");
        // One that always says both is not believed.
        let found = read::module_faults(&config, common::car(&[(LIST, &both)]), module);
        assert!(whole(found).is_none(), "{module}");
    }
}

#[test]
fn a_unit_that_was_not_asked_and_is_busy_is_no_reason_to_ask_again() {
    for (profile, module, other) in [
        ("psa-aee2010", "airbag", "645"),
        ("audi-mqb", "steering", "77D"),
        ("audi-mqb", "engine", "7E9"),
    ] {
        for filler in [Some(0x00), None] {
            let reply = frames(other, &[0x7F, 0x19, 0x21], filler);
            let (car, log) = logged(&[(LIST, &reply)]);
            assert!(read::module_faults(&config(profile, None), car, module).is_err());
            assert_eq!(times(&log, LIST), 1, "{module} {reply}");
        }
    }
}

// ---- NO DATA behind an answer ---------------------------------------------------------------------

/// "NO DATA" means that nothing came. Behind frames it does not say what was wrong with them.
#[test]
fn no_data_does_not_hide_what_came_before_it() {
    for (answer, stops) in [
        // another unit, another identifier, please wait, also in small letters
        ("653 04 62 A0 01 01 00 00 00", true),
        ("652 04 62 A0 02 01 00 00 00", true),
        ("652 03 7F 22 78 00 00 00 00", true),
        ("652 03 7f 22 78 00 00 00 00", true),
        // damaged, or good and yet doubtful
        ("652 10 14 62 A0 01 54 45 53", false),
        ("652 04 62 A0 01 01 00 00 00", false),
    ] {
        for end in ["NO DATA", "BUFFER FULL"] {
            let (car, log) = logged(&[("22A001", &format!("{answer}\r{end}"))]);
            let zones = common::read_zones(&psa(), car, "bsi", None).unwrap();
            assert!(!zones.zones[0].ok, "{answer} {end}");
            let reason = zones.zones[0].reason.as_deref().unwrap();
            assert!(!reason.contains("NO DATA"), "{answer} {end}: {reason}");
            let stopped = sent_after(&log, "22A001").is_empty();
            assert_eq!(stopped, stops, "{answer} {end}: {reason}");
        }
    }
    let (car, log) = logged(&[("03", "7E8 02 47 00 00 00 00 00 00\rNO DATA")]);
    let faults = read::faults(&psa(), car).unwrap();
    assert!(!faults.stored.ok && !faults.pending.ok);
    assert_eq!(sent_after(&log, "03"), [""; 0]);
}

#[test]
fn an_adapter_that_lost_its_settings_is_known_by_small_letters_too() {
    for bare in ["7f 22 31", "62 a0 01 01"] {
        let (car, _) = logged(&[("22A001", bare)]);
        let (mut elm, _) = Elm::start(car).unwrap();
        let answer = elm.request_from(CanId::standard(0x652), &Request::read_identifier(0xA001));
        assert_eq!(answer, Err(ElmError::AdapterReset), "{bare}");
    }
}

// ---- the vehicle number ------------------------------------------------------------------------------

#[test]
fn a_part_of_a_vehicle_number_is_not_one() {
    for data in [&b"T"[..], b"TEST000000000000"] {
        let reply = frames("652", &[&[0x62, 0xF1, 0x90], data].concat(), Some(0x00));
        let mut open = || Ok(car(&[("22F190", &reply)]) as Box<dyn Transport>);
        let modules = ["bsi".to_owned()];
        let full = read::full_read(&psa(), &modules, &mut open, &mut |_| Ok(())).unwrap();
        let full = serde_json::to_value(&full).unwrap();
        let part = &full["modules"][0]["identification"];
        assert_eq!(part["state"], "incomplete", "{}", data.len());
        assert!(part["reason"].as_str().unwrap().contains("17"), "{part}");
    }
}
