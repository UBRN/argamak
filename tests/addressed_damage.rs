//! What is lost, late or not for us in the answers of units that are told apart by an address byte. The
//! rules are those of every other unit; the tester's byte F1 in front of each frame must not hide anything
//! from them. All replies are made up.

mod common;

use argamak::car::{Config, Session, taken_back};
use argamak::common::Source;
use argamak::link::{Line, Transport};
use argamak::read;
use common::late::{LIST, Late, Times, count, end, value};
use common::{car, config, psa, with_session};
use serde_json::{Value, json};
use std::io;
use std::time::Duration;

/// The engine unit: an empty list, the beginning of a longer one, and one with B1003-55 stored.
const EMPTY: &str = "612 F1 03 59 02 FF 00 00 00";
const BEGUN: &str = "612 F1 10 0B 59 02 FF 90 03";
const CODE: &str = "612 F1 10 07 59 02 FF 90 03\r612 F1 21 55 08 00 00 00 00";
/// Its identifier F150 in a filled frame, and the same value in one that is cut behind it.
const FILLED: &str = "612 F1 04 62 F1 50 11 00 00";
const CUT: &str = "612 F1 04 62 F1 50 11";
/// Another value of it that did not come whole.
const OTHER: &str = "612 F1 10 08 62 F1 50 22 33";

fn bmw() -> Config {
    config("bmw-fg", None)
}

/// An engine unit without a code.
fn clean() -> Late {
    Late::new(car(&[(LIST, EMPTY)]))
}

/// What `dtc --module` says; a reason instead of it when nothing is known at all.
fn list_of(module: &str, link: Late) -> (Result<Value, String>, Times) {
    let sent = link.sent();
    let found = read::module_faults(&bmw(), Box::new(link), module);
    (found.map(|found| value(&found)), sent)
}

fn engine(link: Late) -> (Value, Times) {
    let (found, sent) = list_of("engine", link);
    (found.unwrap_or_else(|why| panic!("{why}")), sent)
}

fn identify(link: Late) -> (Value, Times) {
    let sent = link.sent();
    let found = read::identify(&bmw(), Box::new(link), "engine", false).unwrap();
    (value(&found), sent)
}

/// The requests to the car, in order.
fn requests(sent: &Times) -> Vec<String> {
    let sent = sent.lock().unwrap();
    let lines = sent.iter().map(|(_, line)| line.clone());
    lines.filter(|line| !line.starts_with("AT")).collect()
}

fn assert_not_known(found: &Value, what: &str) {
    assert_eq!(found["ok"], false, "{what}: {found}");
    assert!(found["codes"].is_null(), "{what}: {found}");
}

fn assert_seen_once(found: &Value, what: &str) {
    assert_not_known(found, what);
    assert_eq!(found["seen_once"][0]["code"], "B1003-55", "{what}: {found}");
}

// ---- lists of fault codes ------------------------------------------------------------------------

#[test]
fn the_beginning_of_a_list_is_not_forgotten_for_two_empty_ones() {
    let damaged = [
        BEGUN,
        "612 F1 10 0B 59 02 FF 90 ZZ",
        "612 F1 10 0B 59 02 FF",
        "612 F1 21 55 08",
        // without some of its spaces, and in small letters
        "612F1 10 0B 59 02 FF 90 03",
        "612F1100B5902FF9003",
        "612 f1 10 0b 59 02 ff 90 03",
        // the end of its first line and the beginning of the next are lost: no unit 616 is there
        "61612 F1 21 55 08 00 00 00 00",
        // without the address byte, and damaged besides
        "612 10 0B 59 02 FF 90 0",
        "10 0B 59 02 FF 90 03",
        // a single frame with more behind it than its length says
        "612 F1 07 59 02 FF 90 03 5X",
    ];
    for seen in damaged {
        let (found, _) = engine(clean().answer(LIST, 1, &end(seen)));
        assert_not_known(&found, seen);
        // The same late, behind the last answer.
        for late in [seen.to_owned(), end(seen)] {
            let (found, _) = engine(clean().behind(LIST, 2, 100, &late));
            assert_not_known(&found, &late);
        }
    }
    // What may as well be the empty list proves nothing against two good readings.
    for seen in [
        "612 F1 03 59 02 F",
        "612 F1 03 59 02 FF 00 00 0",
        "612 F1 03",
        "612 F1",
        "612F103 59 02 FF 00 00 0",
    ] {
        let (found, sent) = engine(clean().answer(LIST, 1, &end(seen)));
        assert_eq!(found["ok"], true, "{seen}: {found}");
        assert_eq!(found["codes"], json!([]), "{seen}: {found}");
        assert_eq!(count(&sent, LIST), 3, "{seen}");
    }
}

#[test]
fn a_damaged_list_that_may_be_the_one_that_came_twice_is_no_evidence() {
    let coded = || Late::new(car(&[(LIST, CODE)]));
    for seen in [
        "612 F1 10 07 59 02 FF 90 03",
        "612 F1 10 07 59 02 FF 90 03\r612 F1 21 55 08 00 0",
        "612 F1 10 07 59 02 FF 90 03 12 F1 21 55 08 00 00 00 00",
        "612 F1 10 07 59 02 FF\r612 F1 21 55 08 00 00 00 00",
    ] {
        let (found, _) = engine(coded().answer(LIST, 1, &end(seen)));
        assert_eq!(found["ok"], true, "{seen}: {found}");
        assert_eq!(found["codes"][0]["code"], "B1003-55", "{seen}: {found}");
    }
    // One that announces more codes is.
    let (found, _) = engine(coded().answer(LIST, 1, &end(BEGUN)));
    assert_eq!(found["ok"], false, "{found}");
    assert_eq!(found["codes"][0]["code"], "B1003-55", "{found}");
}

#[test]
fn a_whole_list_beside_a_damaged_line_is_not_lost() {
    let beside = format!("{CODE}\r612 F1 21 00");
    let (found, _) = engine(clean().answer(LIST, 1, &end(&beside)));
    assert_seen_once(&found, &beside);
    // Whole as a frame, and no list.
    let odd = "612 F1 04 59 02 FF 90 00 00";
    let (found, _) = engine(clean().answer(LIST, 1, &end(odd)));
    assert_not_known(&found, odd);
}

/// Two lines that ran together, with and without a part that got lost between them.
#[test]
fn joined_lines_are_read_apart_or_not_believed() {
    for joined in [
        format!("{EMPTY} 612 F1 06 59 02 FF 90 03 55"),
        "612 F1 03 59 02 FF 00 007 59 02 FF 90 03".to_owned(),
    ] {
        let (found, _) = engine(clean().answer(LIST, 1, &end(&joined)));
        assert_not_known(&found, &joined);
    }
    let whole = format!("{EMPTY}{CODE}");
    let (found, _) = engine(clean().answer(LIST, 1, &end(&whole)));
    assert_seen_once(&found, &whole);
}

#[test]
fn a_list_behind_silence_or_an_interruption_is_shown() {
    for word in ["NO DATA", "STOPPED"] {
        let together = format!("{word}\r\r>{}", end(CODE));
        let later = clean()
            .answer(LIST, 1, &end(word))
            .behind(LIST, 1, 100, &end(CODE));
        for link in [clean().answer(LIST, 1, &together), later] {
            let (found, sent) = engine(link);
            assert_seen_once(&found, word);
            assert_eq!(count(&sent, LIST), 1, "{word}");
        }
    }
}

#[test]
fn a_late_list_that_cannot_say_what_was_asked_is_a_reason() {
    let late = "612 F1 10 07 59 02 09 90 03\r612 F1 21 55 50 00 00 00 00";
    let (found, _) = engine(clean().behind(LIST, 2, 100, &end(late)));
    assert_eq!(found["ok"], false, "{found}");
    let reason = found["reason"].as_str().unwrap();
    assert!(reason.contains("does not report (09)"), "{reason}");
}

/// The first answer comes once more and is taken for the second, and the true second one is behind it.
#[test]
fn the_first_answer_once_more_does_not_confirm_itself() {
    let link = clean()
        .behind(LIST, 1, 2100, &end(EMPTY))
        .answer(LIST, 2, &end(CODE));
    let (found, sent) = engine(link);
    assert_seen_once(&found, "behind");
    assert_eq!(count(&sent, LIST), 2);
}

/// What comes while the address is switched off again is still from the unit, with F1 in front.
#[test]
fn a_list_that_comes_while_the_unit_is_left_counts() {
    for (reply, name) in [
        (format!("OK\r\r>{}", end(CODE)), "behind"),
        (format!("{CODE}\rOK\r\r>"), "before"),
    ] {
        let (found, sent) = engine(clean().answer("ATCEA", 1, &reply));
        assert_seen_once(&found, name);
        assert_eq!(count(&sent, "ATCEA"), 1);
    }
    let link = clean().behind(LIST, 2, 100, &end(CODE));
    assert_seen_once(&engine(link).0, "late");
}

// ---- whose answer it is --------------------------------------------------------------------------

/// Another unit, or a frame without the tester's byte: nothing more is sent, and there is no list.
#[test]
fn a_frame_of_a_stranger_ends_the_connection() {
    let stranger = "618 F1 03 59 02 FF 00 00 00";
    let bare = "612 03 59 02 FF 00 00 00 00";
    let cases = [
        (stranger.to_owned(), "does not belong"),
        (format!("{EMPTY}\r{stranger}"), "does not belong"),
        (format!("{stranger}\r{EMPTY}"), "does not belong"),
        (bare.to_owned(), "tester's byte F1"),
        (format!("{EMPTY}\r{bare}"), "tester's byte F1"),
        // Damage before or behind it does not hide it, nor does a refusal.
        (format!("612 F1 21 00\r{bare}"), "tester's byte F1"),
        (format!("{bare}\r612 F1 0X"), "tester's byte F1"),
        (
            format!("612 F1 03 7F 19 11 00 00 00\r{bare}"),
            "tester's byte F1",
        ),
        // On one frame of a long answer only.
        (
            "612 10 07 59 02 FF 90 03\r612 F1 21 55 08 00 00 00 00".into(),
            "tester's byte F1",
        ),
        (
            "612 F1 10 07 59 02 FF 90 03\r612 21 55 08 00 00 00 00 00".into(),
            "tester's byte F1",
        ),
    ];
    for (reply, why) in cases {
        for nth in 1..=2 {
            let (found, sent) = list_of("engine", clean().answer(LIST, nth, &end(&reply)));
            let said = match found {
                Ok(found) => {
                    assert_not_known(&found, &reply);
                    found["reason"].to_string()
                }
                Err(why) => why,
            };
            assert!(said.contains(why), "{reply}: {said}");
            assert_eq!(count(&sent, LIST), nth, "{reply}");
        }
    }
}

/// Two units hear the same identifier. Each is asked with its own address, and neither gets the list of the
/// other.
#[test]
fn two_units_behind_one_identifier_are_not_mixed_up() {
    let empty = "618 F1 03 59 02 FF 00 00 00";
    for (name, own, other, address, id) in [
        ("engine", CODE, empty, "12", "612"),
        ("gearbox", empty, CODE, "18", "618"),
    ] {
        let link = Late::new(car(&[(LIST, own)]));
        let (found, sent) = list_of(name, link);
        let found = found.unwrap();
        assert_eq!(found["ok"], true, "{name}: {found}");
        let codes = found["codes"].as_array().unwrap().len();
        assert_eq!(codes, usize::from(name == "engine"), "{name}: {found}");
        for command in [
            format!("ATCEA {address}"),
            format!("ATCRA {id}"),
            format!("ATFCSD {address}300000"),
        ] {
            assert_eq!(count(&sent, &command), 1, "{name}: {command}");
        }
        // The list of the other one, instead of its own.
        let (found, sent) = list_of(name, Late::new(car(&[(LIST, other)])));
        assert!(found.is_err(), "{name}: {found:?}");
        assert_eq!(count(&sent, LIST), 1, "{name}");
    }
}

/// In one command for both, the list of the first comes once more while the second is asked, or while the
/// connection for that is being made, before the address of the second is set.
#[test]
fn a_late_list_of_one_unit_is_noticed_while_another_is_asked() {
    let named = ["engine".to_owned(), "gearbox".to_owned()];
    let without_name = CODE.replace("612 ", "");
    let cases = [
        ("nothing", String::new()),
        ("behind", String::new()),
        ("ATCEA 18", format!("{CODE}\rOK\r\r>")),
        ("ATCEA 18", format!("OK\r\r>{}", end(CODE))),
        ("ATCEA 18", format!("{without_name}\rOK\r\r>")),
    ];
    for (when, reply) in cases {
        let late = when != "nothing";
        // Counted over all connections of the command: the first two readings are of the engine unit.
        let sent = Times::default();
        let mut open = || {
            let mut link = Late::new(car(&[])).log_into(&sent);
            for (nth, id) in [(1, "612"), (2, "612"), (3, "618"), (4, "618")] {
                let empty = format!("{id} F1 03 59 02 FF 00 00 00");
                link = link.answer(LIST, nth, &end(&empty));
            }
            if when == "behind" {
                link = link.behind(LIST, 3, 100, &end(CODE));
            }
            link = link.answer(when, 1, &reply);
            Ok(Box::new(link) as Box<dyn Transport>)
        };
        let full = read::full_read(&bmw(), &named, &mut open, &mut |_| Ok(())).unwrap();
        let full = value(&full);
        let engine = &full["modules"][0]["faults"]["data"];
        assert_eq!(engine["ok"], !late, "{when} {reply:?}: {engine}");
        if late {
            assert_seen_once(engine, when);
        }
    }
}

/// The simulator posing as a real car.
struct Real(Late);

impl Transport for Real {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        Source::Vehicle
    }
}

/// An adapter that says yes to the address command and leaves the address out: no unit hears its own.
#[test]
fn an_adapter_that_only_says_yes_to_the_address_is_named() {
    let link = Late::new(car(&[("ATCEA 12", "OK")]));
    let sent = link.sent();
    let error = read::module_faults(&bmw(), Box::new(Real(link)), "engine");
    let error = error.err().unwrap();
    assert_eq!(count(&sent, LIST), 1);
    for part in ["did not answer", "address command", "without using it"] {
        assert!(error.contains(part), "{part}: {error}");
    }
}

#[test]
fn only_a_yes_switches_the_address_on() {
    for no in ["NOT OK", "NO OK", "?", "NOT OK\rOK?NO"] {
        let (found, sent) = list_of("engine", clean().answer("ATCEA 12", 1, &end(no)));
        assert!(found.is_err(), "{no}: {found:?}");
        assert!(requests(&sent).is_empty(), "{no}: {:?}", requests(&sent));
    }
}

/// Answers without the identifier, with or without what stands before the message: the adapter lost its
/// settings, and the next request would go anywhere.
#[test]
fn an_adapter_that_lost_its_settings_is_asked_nothing_more() {
    for reply in [
        "F1 04 62 F1 50 11",
        "F1 62 F1 50 11",
        "62 F1 50 11",
        "F1 7F 22 31",
        "F1 03 7F 22 31",
        "0: 62 F1 50",
        "f1 04 62 f1 50 11",
        "F1 10 07 62 F1 50 11 22\rF1 21 33 44 00 00 00 00",
        "F11007 62 F1 50 11 22\rF1 21 33 44 00 00 00 00",
    ] {
        let (found, sent) = identify(clean().answer("22F150", 1, &end(reply)));
        assert_eq!(requests(&sent), ["22F101", "22F150"], "{reply}");
        let reason = found["identifiers"][1]["reason"].as_str().unwrap();
        assert!(reason.contains("restarted"), "{reply}: {reason}");
    }
}

// ---- values --------------------------------------------------------------------------------------

#[test]
fn another_answer_later_takes_a_value_back() {
    let read = || Late::new(car(&[("22F150", FILLED)]));
    let during = read().answer("22F18C", 1, &end(OTHER));
    let behind = read().behind("22F18C", 1, 100, &end(OTHER));
    let leaving = read().answer("ATCEA", 1, &format!("OK\r\r>{}", end(OTHER)));
    for (link, name) in [(during, "during"), (behind, "behind"), (leaving, "leaving")] {
        let (found, _) = identify(link);
        let one = &found["identifiers"][1];
        assert_eq!(one["id"], "F150");
        assert_eq!(one["ok"], false, "{name}: {found}");
        assert!(one["raw"].is_null(), "{name}: {found}");
        assert_eq!(found["complete"], false, "{name}: {found}");
    }
}

/// A standard question in between: what the unit says late is still read as from it.
#[test]
fn another_answer_while_the_address_is_switched_takes_a_value_back() {
    let config = bmw();
    let module = config.profile.module("engine").unwrap();
    for command in ["ATCEA", "ATSH 7DF", "ATCRA 7E8", "010C"] {
        let reply = match command {
            "010C" => "7E8 04 41 0C 1A F8 00 00 00",
            _ => "OK",
        };
        let link = Late::new(car(&[("22F150", FILLED)]));
        let link = link.answer(command, 1, &end(&format!("{reply}\r\r>{OTHER}")));
        let mut session = Session::open(&config, Box::new(link), module).unwrap();
        assert!(session.read(0xF150).data.is_ok());
        let _ = session.engine_value(0x0C);
        let strays = session.leave().strays;
        assert!(
            taken_back(&strays, module, 0xF150).is_some(),
            "{command}: {strays:?}"
        );
    }
}

/// What is taken of this reply on a new connection, and how often it is asked for.
fn asked_for(reply: &str) -> (Option<Vec<u8>>, usize) {
    let config = bmw();
    let module = config.profile.module("engine").unwrap();
    let link = Late::new(car(&[("22F150", reply)]));
    let sent = link.sent();
    let mut session = Session::open(&config, Box::new(link), module).unwrap();
    let data = session.read(0xF150).data;
    (data.ok(), count(&sent, "22F150"))
}

#[test]
fn a_frame_of_seven_bytes_behind_the_address_proves_itself() {
    // Filled to eight bytes with F1, or cut and ending as no filler does.
    assert_eq!(asked_for(FILLED), (Some(vec![0x11]), 1));
    assert_eq!(asked_for(CUT), (Some(vec![0x11]), 1));
    // Cut, and it may as well be filler.
    let zero = "612 F1 04 62 F1 50 20";
    assert_eq!(asked_for(zero), (Some(vec![0x20]), 2));
    // Six bytes of data fill the frame, seven need a second one.
    let six = "612 F1 06 62 F1 50 11 22 00";
    assert_eq!(asked_for(six), (Some(vec![0x11, 0x22, 0x00]), 1));
    let seven = "612 F1 10 07 62 F1 50 11 22\r612 F1 21 33 44 00 00 00 00";
    assert_eq!(asked_for(seven), (Some(vec![0x11, 0x22, 0x33, 0x44]), 1));
    // Filled in part only, so something is missing.
    assert_eq!(asked_for("612 F1 04 62 F1 50 11 00").0, None);
    // Filled with two kinds of byte: two lines may have run together.
    let mixed = "612 F1 04 62 F1 50 11 00 FF";
    assert_eq!(asked_for(mixed), (Some(vec![0x11]), 2));
}

/// "Please wait" is only what stands at the beginning of a message.
#[test]
fn data_that_looks_like_please_wait_is_data() {
    let data = "612 F1 10 08 62 F1 50 11 22\r612 F1 21 7F 22 78";
    assert_eq!(
        asked_for(data),
        (Some(vec![0x11, 0x22, 0x7F, 0x22, 0x78]), 1)
    );
    // The last digit may be filler.
    let data = "612 F1 10 08 62 F1 50 11 22\r612 F1 21 7F 22 70";
    assert_eq!(
        asked_for(data),
        (Some(vec![0x11, 0x22, 0x7F, 0x22, 0x70]), 2)
    );
    // The address byte itself is data behind the first place.
    let data = "612 F1 10 08 62 F1 50 F1 F1\r612 F1 21 F1 F1 F1 00 00 00";
    assert_eq!(
        asked_for(data),
        (Some(vec![0xF1, 0xF1, 0xF1, 0xF1, 0xF1]), 1)
    );
}

/// A unit that fills its frames, and then gives one that ends in what it fills with, lost something.
#[test]
fn a_cut_frame_of_a_unit_that_fills_its_frames_is_not_believed() {
    let cut = "612 F1 04 62 F1 8C 00";
    let link = Late::new(car(&[("22F150", FILLED), ("22F18C", cut)]));
    let (found, _) = identify(link);
    assert_eq!(found["identifiers"][1]["ok"], true, "{found}");
    assert_eq!(found["identifiers"][2]["ok"], false, "{found}");
    // In a list more than one kind of filler is damage.
    let odd = "612 F1 03 59 02 FF 00 00 FF";
    let (found, _) = list_of("engine", Late::new(car(&[(LIST, odd)])));
    assert!(found.is_err(), "{found:?}");
}

/// What nobody can see: the middle of two lines is lost, and what is left is a frame like any other. The
/// value of one unit then stands under the name of another.
#[test]
fn two_lines_that_became_one_whole_frame_cannot_be_told_apart() {
    let left = "612 F1 04 62 F1 50 22 00 00";
    assert_eq!(asked_for(left), (Some(vec![0x22]), 1));
}

// ---- sessions and safety units -------------------------------------------------------------------

#[test]
fn a_special_session_is_opened_only_when_it_was_allowed() {
    let refused = "612 F1 03 7F 22 31 00 00 00";
    let ask = |config: &Config| {
        let link = Late::new(car(&[("22F150", refused), ("1003", "612 F1 02 50 03")]));
        let sent = link.sent();
        let found = read::identify(config, Box::new(link), "engine", false).unwrap();
        assert!(!found.identifiers[1].ok);
        sent
    };
    assert_eq!(count(&ask(&bmw()), "1003"), 0);
    assert_eq!(count(&ask(&with_session(bmw(), "engine")), "1003"), 1);
}

#[test]
fn a_safety_unit_is_asked_twice_at_most_and_once_after_anything_but_a_list() {
    let empty = "629 F1 03 59 02 FF 00 00 00";
    let (found, sent) = list_of("dsc", Late::new(car(&[(LIST, empty)])));
    assert_eq!(found.unwrap()["ok"], true);
    assert_eq!(count(&sent, LIST), 2);
    for first in [
        "629 F1 03 7F 19 11 00 00 00",
        "629 F1 03 7F 19 21 00 00 00",
        "629 F1 03 7F 19 78 00 00 00",
        "629 F1 03 7F 19 7",
        "NO DATA",
    ] {
        let link = Late::new(car(&[(LIST, empty)])).answer(LIST, 1, &end(first));
        let (found, sent) = list_of("dsc", link);
        assert!(found.is_err() || found.is_ok_and(|f| f["ok"] == false));
        assert_eq!(count(&sent, LIST), 1, "{first}");
        assert_eq!(count(&sent, "1003"), 0, "{first}");
    }
    // The beginning of a list and nothing else: a second time, and no third.
    let begun = "629 F1 10 0B 59 02 FF 90 03";
    let link = Late::new(car(&[(LIST, empty)])).answer(LIST, 1, &end(begun));
    let (found, sent) = list_of("dsc", link);
    assert_not_known(&found.unwrap(), begun);
    assert_eq!(count(&sent, LIST), 2);
}

/// The address is on, or nobody knows, and a later setting fails.
#[test]
fn a_setup_that_fails_says_that_the_address_may_be_on() {
    for (command, reply) in [
        ("ATCEA 12", String::new()),
        ("ATCEA 12", format!("{EMPTY}\rOK\r\r>")),
        // Half a yes is no clear no.
        ("ATCEA 12", end("O")),
        ("ATCRA 612", end("?")),
        ("ATFCSM 1", end("CAN ERROR")),
        ("ATSTFF", end("STOPPED")),
    ] {
        let (found, sent) = list_of("engine", clean().answer(command, 1, &reply));
        let error = found.unwrap_err();
        assert!(error.contains("unit's address"), "{command}: {error}");
        let last = sent.lock().unwrap().last().cloned().unwrap().1;
        assert_eq!(last, command, "nothing more is sent");
    }
    // A clear no: it is off.
    let (found, _) = list_of("engine", clean().answer("ATCEA 12", 1, &end("?")));
    assert!(!found.unwrap_err().contains("unit's address"));
    // A unit without one has nothing to say about it.
    let link = Late::new(car(&[])).answer("ATCRA 652", 1, &end("?"));
    let found = read::module_faults(&psa(), Box::new(link), "bsi");
    assert!(!found.err().unwrap().contains("unit's address"));
}

/// What the adapter reports behind the last answer may be about any of them.
#[test]
fn an_error_behind_the_last_answer_makes_the_reading_not_whole() {
    let plain = "652 07 59 02 FF 90 03 55 08";
    let late = end("CAN ERROR");
    for (config, name, list, did) in [
        (bmw(), "engine", CODE, "22F18C"),
        (psa(), "bsi", plain, "22F080"),
    ] {
        let empty = list.replace("10 07 59", "03 59").replace("07 59", "03 59");
        let empty = empty.split(" 90 03").next().unwrap().to_owned();
        for (list, codes) in [(list, 1), (empty.as_str(), 0)] {
            let link = Late::new(car(&[(LIST, list)])).behind(LIST, 2, 100, &late);
            let found = read::module_faults(&config, Box::new(link), name).unwrap();
            let found = value(&found);
            assert_eq!(found["ok"], false, "{name}: {found}");
            let reason = found["reason"].as_str().unwrap();
            assert!(reason.contains("CAN bus error"), "{name}: {reason}");
            let given = found["codes"].as_array().map_or(0, Vec::len);
            assert_eq!(given, codes, "{name}: {found}");
            assert!(found["notes"].to_string().contains("CAN bus error"));
        }
        let link = Late::new(car(&[])).behind(did, 1, 100, &late);
        let found = read::identify(&config, Box::new(link), name, false).unwrap();
        assert!(!found.complete, "{name}");
        assert!(
            found
                .notes
                .iter()
                .any(|note| note.contains("CAN bus error"))
        );
        // A full reading gives the reason once.
        let mut open = || {
            let link = Late::new(car(&[(LIST, list)])).behind(LIST, 2, 100, &late);
            Ok(Box::new(link) as Box<dyn Transport>)
        };
        let full = read::full_read(&config, &[name.to_owned()], &mut open, &mut |_| Ok(()));
        let full = value(&full.unwrap());
        let codes = &full["modules"][0]["faults"];
        assert_eq!(codes["state"], "incomplete", "{name}: {codes}");
        let reason = codes["reason"].as_str().unwrap();
        assert_eq!(
            reason.matches("behind the last answer").count(),
            1,
            "{name}: {reason}"
        );
    }
    // Behind the last setting of all.
    let link = clean().answer("ATCEA", 1, &format!("OK\r\r>{late}"));
    assert_eq!(engine(link).0["ok"], false);
}

/// Nothing is sent on a connection that is given up, so the adapter may still use the address.
#[test]
fn an_address_that_could_not_be_switched_off_is_said() {
    let link = clean().answer(LIST, 1, &end("STOPPED"));
    let (found, sent) = list_of("engine", link);
    let error = found.unwrap_err();
    assert!(error.contains("unit's address"), "{error}");
    assert_eq!(count(&sent, "ATCEA"), 0);
}
