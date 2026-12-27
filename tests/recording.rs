//! `--record`: the conversation with an adapter in a file, so that one try at a car can be looked at
//! later. What may say whose car it is must never get into that file.

mod common;

use argamak::car::{Config, Recording};
use argamak::common::Source;
use argamak::link::{Line, Transport};
use argamak::read;
use common::{Dice, config, psa, scratch, vehicle};
use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;
use std::{fs, io};

/// Runs `read` on a recorded car and gives the recording.
fn recorded(
    name: &str,
    config: &Config,
    car: Box<dyn Transport>,
    read: impl FnOnce(&Config, Box<dyn Transport>),
) -> String {
    let file = scratch(name).join("talk.txt");
    let recording = Recording::create(&file, config).unwrap();
    read(config, recording.wrap(car));
    recording.finish().unwrap();
    let text = fs::read_to_string(&file).unwrap();
    fs::remove_dir_all(file.parent().unwrap()).unwrap();
    text
}

/// Plays a recording back. Hidden bytes come back as the letter X.
struct Replay(VecDeque<(String, Vec<u8>)>, VecDeque<u8>);

fn unescaped(text: &str) -> Vec<u8> {
    let text = text.replace("xx", "58").replace("\\r", "\r");
    assert!(!text.contains('\\'), "{text}");
    text.into_bytes()
}

impl Replay {
    fn new(recording: &str) -> Replay {
        let mut talk: VecDeque<(String, Vec<u8>)> = VecDeque::new();
        for line in recording.lines().filter(|line| !line.starts_with('#')) {
            let line = line.trim_start().split_once(' ').unwrap().1;
            match line.split_at(2) {
                ("> ", sent) => talk.push_back((sent.to_owned(), Vec::new())),
                ("< ", heard) => talk.back_mut().unwrap().1.extend(unescaped(heard)),
                _ => {}
            }
        }
        Replay(talk, VecDeque::new())
    }
}

impl Transport for Replay {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        let (sent, heard) = self.0.pop_front().ok_or(io::ErrorKind::UnexpectedEof)?;
        assert_eq!(sent, line.text());
        self.1.extend(heard);
        Ok(())
    }
    fn receive(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
        let bytes: Vec<u8> = self.1.drain(..).collect();
        Ok((!bytes.is_empty()).then_some(bytes))
    }
    fn source(&self) -> Source {
        Source::Vehicle
    }
}

/// Every way to write bytes that this could be found by.
fn traces(secret: &[u8]) -> Vec<String> {
    let pairs: Vec<String> = secret.iter().map(|b| format!("{b:02X}")).collect();
    // Three bytes in a row are in one frame somewhere, whatever the first one is.
    let mut found: Vec<String> = pairs.windows(3).map(|three| three.join(" ")).collect();
    found.push(pairs.concat());
    found.push(String::from_utf8_lossy(secret).into_owned());
    found
}

fn assert_hidden(text: &str, secret: &[u8]) {
    for trace in traces(secret) {
        assert!(!text.contains(&trace), "{trace} is in\n{text}");
    }
}

const VIN: &[u8] = b"TEST0000000000001";
const SERIAL: &[u8] = b"SIMSN000000042";

// ---- what is in it --------------------------------------------------------------------

#[test]
fn a_recording_can_be_played_back_with_the_same_result() {
    let config = psa();
    let faulty = [
        ("0A", "NO DATA"),
        ("0100", "SEARCHING...\r7E8 06 41 00 9E 3E 80 01 00"),
    ];
    let mut first = String::new();
    let text = recorded("same", &config, vehicle(&faulty), |config, car| {
        first = serde_json::to_string(&read::faults(config, car).unwrap()).unwrap();
    });
    let again = read::faults(&config, Box::new(Replay::new(&text))).unwrap();
    assert_eq!(serde_json::to_string(&again).unwrap(), first);

    let mut first = String::new();
    let text = recorded("same-live", &config, vehicle(&[]), |config, car| {
        first = serde_json::to_string(&read::live(config, car, &[], 3).unwrap()).unwrap();
    });
    let again = read::live(&config, Box::new(Replay::new(&text)), &[], 3).unwrap();
    assert_eq!(serde_json::to_string(&again).unwrap(), first);
}

#[test]
fn it_says_what_it_is_and_has_both_directions_with_times() {
    let text = recorded(
        "both",
        &psa(),
        vehicle(&[("0A", "STOPPED")]),
        |config, car| {
            let _ = read::faults(config, car);
        },
    );
    assert!(text.starts_with("# argamak "), "{text}");
    assert!(
        text.contains("psa-aee2010") && text.contains("xx"),
        "{text}"
    );
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let (time, rest) = line.trim_start().split_once(' ').unwrap();
        assert!(time.parse::<u64>().is_ok(), "{line}");
        assert!(["> ", "< ", "! "].contains(&&rest[..2]), "{line}");
    }
    assert!(text.contains("> ATZ\n") && text.contains("< 7E8 04 43 01 01 71 00 00 00\\r\n"));
    // and why nothing came after it
    assert!(text.contains("! ") && text.contains("STOPPED)"), "{text}");
}

#[test]
fn a_reply_that_never_ends_is_in_it() {
    let mut car = common::car(&[]);
    car.hang("03");
    let text = recorded(
        "hangs",
        &psa(),
        Box::new(common::Vehicle(car)),
        |config, car| {
            let _ = read::faults(config, car);
        },
    );
    assert!(
        text.contains("> 03\n") && text.contains("did not finish"),
        "{text}"
    );
}

// ---- what must not be in it -----------------------------------------------------------

#[test]
fn the_vin_the_serial_number_and_every_setting_are_hidden() {
    let text = recorded("zones", &psa(), vehicle(&[]), |config, car| {
        // The person sees it on the screen, and it is still not recorded.
        let plan = read::plan_zones(config, "bsi", None).unwrap();
        read::read_zones(config, car, plan, true).unwrap();
    });
    assert!(text.contains("> 22F190\n"));
    assert_hidden(&text, VIN);
    assert_hidden(&text, SERIAL);
    // The shape stays: who answered, how long it is, and to which question.
    assert!(text.contains("< 652 10 14 62 F1 90 xx xx xx\\r"), "{text}");
    assert!(text.contains("< 652 21 xx xx xx xx xx xx xx\\r"), "{text}");
    assert!(text.contains("< 652 04 62 A0 01 xx xx xx xx\\r"), "{text}");
    // A refusal says nothing about the car.
    assert!(text.contains("652 03 7F 22 31 00 00 00 00"), "{text}");
    // The part number tells which kind of unit it is, and is needed for that.
    assert!(text.contains("62 F0 80 98 09 15"), "{text}");
}

#[test]
fn part_numbers_of_a_volvo_are_shown_and_its_serial_number_is_not() {
    let volvo = config("volvo-spa", None);
    let text = recorded("volvo", &volvo, vehicle(&[]), |config, car| {
        read::identify(config, car, "cem", true).unwrap();
    });
    assert!(text.contains("62 F1 20 99"), "{text}");
    assert!(
        text.contains("< 1F 40 2E 80 07 62 F1 8C xx xx xx xx\\r"),
        "{text}"
    );
    assert_hidden(&text, b"SIM1");
}

#[test]
fn identity_data_is_hidden_wherever_it_turns_up() {
    let pairs: Vec<String> = VIN.iter().map(|b| format!("{b:02X}")).collect();
    let frames = format!(
        "7E8 10 14 49 02 01 {}\r7E8 21 {}\r7E8 22 {}",
        pairs[..3].join(" "),
        pairs[3..10].join(" "),
        pairs[10..].join(" ")
    );
    let bare = format!("49 02 01 {}", pairs.join(" "));
    let glued = frames.replace(' ', "");
    let ascii = String::from_utf8(VIN.to_vec()).unwrap();
    let mixed = format!("{frames}<DATA ERROR");
    let part = format!("62 F0 80 {}", pairs.join(" "));
    let long = format!(
        "652 10 14 {}",
        part[..17].to_owned() + "\r652 21 " + &part[18..38]
    ) + "\r652 22 "
        + &part[39..];
    // An answer to another tool, a reply that lost its shape, and one that is inside a part number.
    for reply in [&frames, &bare, &glued, &ascii, &mixed, &long] {
        for command in ["ATZ", "ATRV", "0100", "03", "22F080", "22A001"] {
            let car = vehicle(&[(command, reply)]);
            let text = recorded("anywhere", &psa(), car, |config, car| {
                let modules = ["bsi".to_owned()];
                let mut car = Some(car);
                let mut open = || car.take().ok_or_else(|| "gone".to_owned());
                let _ = read::test_report(config, read::About::default(), &modules, &mut open);
            });
            assert_hidden(&text, VIN);
        }
    }
}

/// Damage on the way must not bring out what a whole reply hides.
#[test]
fn a_damaged_reply_gives_nothing_away() {
    let mut dice = Dice::new(9);
    let pairs: Vec<String> = VIN.iter().map(|b| format!("{b:02X}")).collect();
    let whole = format!(
        "652 10 14 62 F1 90 {}\r652 21 {}\r652 22 {}",
        pairs[..3].join(" "),
        pairs[3..10].join(" "),
        pairs[10..].join(" ")
    );
    for _ in 0..300 {
        let reply = String::from_utf8_lossy(&dice.damaged(whole.as_bytes())).into_owned();
        let text = recorded(
            "damaged",
            &psa(),
            vehicle(&[("22F190", &reply)]),
            |config, car| {
                let _ = common::read_zones(config, car, "bsi", Some("F190"));
            },
        );
        // What the damage itself put in is not the car's.
        for three in pairs.windows(3) {
            assert!(!text.contains(&three.join(" ")), "{reply:?}\n{text}");
        }
    }
}

// ---- the file and the command ------------------------------------------------------------

struct Desk(PathBuf);

impl Desk {
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_argamak"))
            .env("ARGAMAK_STORE", self.0.join("store"))
            .env("ARGAMAK_ZONES_DIR", common::fixtures())
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn file(&self) -> PathBuf {
        self.0.join("talk.txt")
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn says(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn every_reading_command_can_be_recorded_and_the_file_is_private() {
    let desk = Desk(scratch("record-cli"));
    for args in [
        &["status"][..],
        &["dtc"],
        &["live", "rpm"],
        &["report"],
        &["--profile", "psa-aee2010", "identify", "bsi"],
        &["--profile", "psa-aee2010", "dtc", "--module", "abs"],
        &[
            "--profile",
            "psa-aee2010",
            "zones",
            "bsi",
            "--show-identity",
        ],
        &["--profile", "psa-aee2010", "backup", "bsi", "--out", "."],
    ] {
        let output = desk.run(&[&["--record", "talk.txt"], args].concat());
        assert!(matches!(output.status.code(), Some(0 | 3)), "{args:?}");
        assert!(says(&output).contains("talk.txt"), "{}", says(&output));
        let mode = fs::metadata(desk.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let text = fs::read_to_string(desk.file()).unwrap();
        assert!(
            text.contains("> ATZ\n") && text.contains("simulator"),
            "{args:?}"
        );
        assert_hidden(&text, VIN);
        assert_hidden(&text, SERIAL);
        fs::remove_file(desk.file()).unwrap();
    }
}

#[test]
fn a_file_that_is_there_is_kept_and_nothing_is_opened() {
    let desk = Desk(scratch("record-kept"));
    fs::write(desk.file(), "mine").unwrap();
    // A port that is not there would give another error if it were tried.
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "--record",
        "talk.txt",
        "status",
    ];
    let output = desk.run(&port);
    assert_eq!(output.status.code(), Some(1));
    assert!(says(&output).contains("already"), "{}", says(&output));
    assert_eq!(fs::read_to_string(desk.file()).unwrap(), "mine");
}

#[test]
fn a_wrong_argument_leaves_no_file_and_a_failed_try_does() {
    let desk = Desk(scratch("record-failed"));
    let output = desk.run(&["--record", "talk.txt", "live", "boost"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!desk.file().exists());
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "--record",
        "talk.txt",
        "status",
    ];
    assert_eq!(desk.run(&port).status.code(), Some(1));
    let text = fs::read_to_string(desk.file()).unwrap();
    assert!(text.contains("could not be opened"), "{text}");
    assert!(
        !text.contains("no-such-port"),
        "a name can be a person's: {text}"
    );
}

#[test]
fn only_what_reads_the_car_from_the_command_line_can_be_recorded() {
    let desk = Desk(scratch("record-others"));
    let apply = ["apply", "x"];
    for args in [
        &["mcp"][..],
        &["profiles"],
        &["ports"],
        &apply,
        &["recover"],
        &["undo"],
    ] {
        let output = desk.run(&[&["--record", "talk.txt"], args].concat());
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            says(&output).contains("--record"),
            "{args:?}: {}",
            says(&output)
        );
        assert!(!Path::new(&desk.file()).exists());
    }
}
