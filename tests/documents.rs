//! The documents are what most people read first, so what they claim is checked where a program can
//! check it: links lead somewhere, the examples in docs/TRY.md print what they say, and the warning
//! about old cars is there.

mod common;

use argamak::car::{Elm, Recording, Request};
use argamak::link::Transport;
use argamak::link::sim::Simulator;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap()
}

const DOCUMENTS: [&str; 12] = [
    "README.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "THIRD_PARTY.md",
    "docs/CARPLAY.md",
    "docs/DESIGN.md",
    "docs/FIRST_READ.md",
    "docs/KNOWLEDGE.md",
    "docs/SAFETY.md",
    "docs/TRY.md",
    "docs/WEB.md",
    ".github/ISSUE_TEMPLATE/car-test-report.yml",
];

/// The name under which a heading can be linked to, as GitHub makes it.
fn anchor(heading: &str) -> String {
    let kept = heading.trim().to_lowercase();
    let kept = kept
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_".contains(*c));
    kept.collect::<String>().replace(' ', "-")
}

#[test]
fn links_inside_the_repository_lead_somewhere() {
    for name in DOCUMENTS.iter().filter(|name| name.ends_with(".md")) {
        let text = read(name);
        let folder = root().join(name).parent().unwrap().to_path_buf();
        for link in text.split("](").skip(1) {
            let link = link.split(')').next().unwrap();
            if link.starts_with("http") {
                continue;
            }
            let (file, part) = link.split_once('#').unwrap_or((link, ""));
            let file: PathBuf = match file {
                "" => root().join(name),
                _ => folder.join(file),
            };
            assert!(file.exists(), "{name}: {link}");
            if !part.is_empty() {
                let text = std::fs::read_to_string(&file).unwrap();
                let headings = text.lines().filter_map(|line| line.strip_prefix('#'));
                let mut anchors = headings.map(|line| anchor(line.trim_start_matches('#')));
                assert!(anchors.any(|one| one == part), "{name}: {link}");
            }
        }
    }
}

#[test]
fn cars_that_must_not_be_connected_are_named_first_thing() {
    for name in ["README.md", "docs/SAFETY.md"] {
        let text = read(name);
        assert!(
            text.contains("4Runner") && text.contains("bar.ca.gov"),
            "{name}"
        );
    }
}

#[test]
fn no_document_has_a_long_dash() {
    for name in DOCUMENTS {
        assert!(!read(name).contains('\u{2014}'), "{name}");
    }
}

fn is_command(block: &[String]) -> bool {
    block[0].starts_with("./target/release/argamak")
}

/// The indented blocks of docs/TRY.md that start with the program, each with the block after it.
fn examples(text: &str) -> Vec<(String, Vec<String>)> {
    let mut blocks: Vec<Vec<String>> = vec![vec![]];
    for line in text.lines() {
        match line.strip_prefix("    ") {
            Some(code) => blocks.last_mut().unwrap().push(code.to_owned()),
            None if line.is_empty() || blocks.last().unwrap().is_empty() => blocks.push(vec![]),
            None => blocks.extend([vec![], vec!["(text)".to_owned()], vec![]]),
        }
    }
    blocks.retain(|block| !block.is_empty());
    blocks
        .windows(2)
        // A command that is followed by another command shows no output.
        .filter(|pair| is_command(&pair[0]) && !is_command(&pair[1]) && pair[1][0] != "(text)")
        .map(|pair| (pair[0].join(" "), pair[1].clone()))
        .collect()
}

/// A line with "..." is right when it starts and ends as shown.
fn alike(shown: &str, printed: &str) -> bool {
    match shown.split_once("...") {
        Some((start, end)) => printed.starts_with(start) && printed.ends_with(end),
        None => shown == printed,
    }
}

#[test]
fn the_examples_print_what_the_page_says() {
    let store = std::env::temp_dir().join(format!("argamak-try-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store);
    let examples = examples(&read("docs/TRY.md"));
    assert!(examples.len() >= 6, "{}", examples.len());
    for (command, shown) in examples {
        let output = Command::new(env!("CARGO_BIN_EXE_argamak"))
            .current_dir(root())
            .env("ARGAMAK_STORE", &store)
            .env_remove("ARGAMAK_ZONES_DIR")
            .args(command.split_whitespace().skip(1))
            .output()
            .unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        let printed: Vec<&str> = printed.lines().collect();
        assert_eq!(printed.len(), shown.len(), "{command}: {printed:#?}");
        for (shown, printed) in shown.iter().zip(printed) {
            assert!(
                alike(shown, printed),
                "{command}\nshown:   {shown}\nprinted: {printed}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&store);
}

/// The words of a command as a shell takes them, for the plain quotes used in the documents.
fn words(command: &str) -> Vec<String> {
    let parts = command.split('"').enumerate();
    let words = parts.flat_map(|(at, part)| match at % 2 {
        0 => part.split_whitespace().map(str::to_owned).collect(),
        _ => vec![part.to_owned()],
    });
    words.collect()
}

/// The boxes of docs/FIRST_READ.md with their lines as they are pasted.
fn boxes() -> Vec<String> {
    let page = read("docs/FIRST_READ.md");
    let mut boxes = vec![String::new()];
    for line in page.lines() {
        match line.strip_prefix("        ") {
            Some(line) => boxes.last_mut().unwrap().extend([line, "\n"]),
            None => boxes.push(String::new()),
        }
    }
    boxes.retain(|lines| !lines.is_empty());
    boxes
}

/// At a car nobody can look up what a command was meant to be. `--help` behind it checks the words before
/// it and opens nothing.
#[test]
fn the_commands_of_the_first_reading_exist() {
    let boxes = boxes().concat();
    let commands = boxes
        .lines()
        .filter_map(|line| line.strip_prefix("./target/release/argamak "));
    let commands: Vec<&str> = commands.collect();
    assert_eq!(commands.len(), 11);
    for command in commands {
        let command = command.split(" | ").next().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_argamak"))
            .args(words(command))
            .arg("--help")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{command}: {error}");
        let recorded = command.contains("--ble IOS-Vlink ") && command.contains("--record ");
        let connects_to_nothing = ["ports --scan", "--version"].contains(&command);
        assert!(recorded || connects_to_nothing, "{command}");
        // A full reading of the brakes, the airbag or the steering is nothing for the first day.
        let safety = ["abs", "airbag", "steering"].map(|name| format!("--module {name}"));
        assert!(
            !safety.iter().any(|name| command.contains(name)),
            "{command}"
        );
    }
}

/// A home directory in which the page is followed.
struct Home(PathBuf);

impl Home {
    /// One in which the folder for the first reading is made as the page says.
    fn new(name: &str) -> Home {
        let home = Home(common::scratch(name));
        let boxes = boxes();
        let first = boxes.iter().find(|lines| lines.starts_with("mkdir"));
        let (printed, error) = home.paste(first.unwrap());
        assert_eq!((&printed[..], &error[..]), ("CAN ERROR\n", ""));
        home
    }

    /// Runs lines of the page on the simulator. Gives what they print, and what goes beside that.
    fn paste(&self, lines: &str) -> (String, String) {
        let lines = lines
            .replace("./target/release/argamak", "\"$ARGAMAK\"")
            .replace("--ble IOS-Vlink ", "");
        let output = Command::new("sh")
            .args(["-c", &lines])
            .current_dir(root())
            .env("HOME", &self.0)
            .env("ARGAMAK", env!("CARGO_BIN_EXE_argamak"))
            .env("ARGAMAK_STORE", self.0.join("store"))
            .env_remove("ARGAMAK_ZONES_DIR")
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(output.stdout), text(output.stderr))
    }

    /// What the second line of the first step finds in this recording.
    fn found_in(&self, recording: &str) -> String {
        std::fs::write(self.0.join("first-read/1-status.txt"), recording).unwrap();
        let boxes = boxes();
        let box_of_step = boxes.iter().find(|lines| lines.contains("1-status.txt"));
        let (printed, error) = self.paste(box_of_step.unwrap().lines().nth(1).unwrap());
        assert_eq!(error, "");
        printed
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// With an adapter and a car that have nothing wrong, the second line of a step prints nothing.
#[test]
fn every_step_of_the_first_reading_ends_as_the_page_says() {
    let home = Home::new("first-read");
    let boxes = boxes();
    let steps = boxes.iter().filter(|lines| lines.contains("--record "));
    let mut names = Vec::new();
    for step in steps {
        let lines: Vec<&str> = step.lines().collect();
        let [reads, looks, more @ ..] = &lines[..] else {
            panic!("not two lines: {step}");
        };
        let name = reads.split("--record ~/first-read/").nth(1).unwrap();
        let name = name.split(".txt").next().unwrap();
        // The second line looks through what the first one has just recorded, and nothing else.
        assert!(
            looks.ends_with(&format!(" ~/first-read/{name}.txt")),
            "{step}"
        );
        assert!(
            looks.starts_with("grep -iEf ~/first-read/stop-words "),
            "{step}"
        );
        let (text, beside) = home.paste(reads);
        assert!(text.contains("source: simulator"), "{step}: {text}");
        assert!(beside.contains("recorded in"), "{step}: {beside}");
        assert_eq!(home.paste(looks), (String::new(), String::new()), "{step}");
        // Every file that a box names is of the same try, so one new name in all places is enough.
        let files = step.matches("~/first-read/").count();
        let same = step.matches(&format!("~/first-read/{name}")).count();
        assert_eq!(files, same + 1, "all but the list of words: {step}");
        match more {
            [] => {}
            [vin] => assert!(
                home.paste(vin).0.contains("\"TEST0000000000001\""),
                "{step}"
            ),
            _ => panic!("too many lines: {step}"),
        }
        if reads.contains(" | tee ") {
            let kept = home.0.join(format!("first-read/{name}-screen.txt"));
            assert_eq!(std::fs::read_to_string(kept).unwrap(), text);
        }
        names.push(name.to_owned());
    }
    assert_eq!(names.len(), 8);
    let vin = boxes.iter().filter(|lines| lines.contains("(VIN)"));
    assert!(vin.eq(boxes.iter().filter(|lines| lines.contains("/5-full.txt"))));
}

/// What is recorded of this car.
fn recorded(car: Box<Simulator>, read: impl FnOnce(Box<dyn Transport>)) -> String {
    let dir = common::scratch(&format!("stop-{:?}", std::thread::current().id()));
    let file = dir.join("talk.txt");
    let recording = Recording::create(&file, &common::psa()).unwrap();
    read(recording.wrap(car));
    recording.finish().unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    text
}

#[test]
fn a_busy_unit_is_found_whatever_it_was_asked_for() {
    let home = Home::new("first-read-busy");
    let mut services = 0;
    for service in 0..=0xFF {
        let ways: [&[u8]; 6] = [
            &[],
            &[0x01],
            &[0x0C],
            &[0x0C, 0x00],
            &[0x02, 0x09],
            &[0xF1, 0x90],
        ];
        let mut requests = ways
            .iter()
            .filter_map(|rest| Request::new(&[&[service], *rest].concat()).ok());
        let Some(request) = requests.next() else {
            continue;
        };
        services += 1;
        let sent: String = request.bytes().iter().map(|b| format!("{b:02X}")).collect();
        let other = "7E9 02 41 00 00 00 00 00 00";
        for busy in [
            format!("7E8 03 7F {service:02X} 21"),
            format!("7E8 03 7F {service:02X} 21 00 00 00 00"),
            format!("7E8 03 7F  {service:02X} 21 00 00 00 00"),
            // A lost space, or a lost line end. What is left of such a line is hidden in the recording.
            format!("7E8 03 7F{service:02X} 21 00 00 00 00"),
            format!("7E8 03 7F {service:02X}21 00 00 00 00"),
            format!("{other}7E8 03 7F {service:02X} 21 00 00 00 00"),
        ] {
            // It answers the next time, and the screen does not tell.
            let mut car = common::car(&[]);
            car.answer_first(&sent, &busy);
            let text = recorded(car, |link| {
                let (mut elm, _) = Elm::start(link).unwrap();
                let _ = elm.request(&request);
            });
            assert!(!home.found_in(&text).is_empty(), "{busy}\n{text}");
        }
        // Another refusal is a result.
        let refused = format!("7E8 03 7F {service:02X} 31 00 00 00 00");
        let text = recorded(common::car(&[(&sent, &refused)]), |link| {
            let (mut elm, _) = Elm::start(link).unwrap();
            let _ = elm.request(&request);
        });
        assert_eq!(home.found_in(&text), "", "{refused}");
    }
    assert_eq!(services, 10);
}

/// The bytes of a busy answer can stand in any other one, where they mean something else.
#[test]
fn an_answer_that_looks_busy_inside_is_not_found() {
    let home = Home::new("first-read-bytes");
    let long = "7E8 10 0A 43 04 01 7F 01 21\r7E8 21 01 7F 03 21 00 00 00";
    for stored in ["7E8 06 43 02 01 7F 01 21 00", long] {
        let car = common::car(&[
            ("0100", "7E8 06 41 00 BE 7F 01 21 00"),
            ("03", stored),
            ("0A", "7E8 06 4A 02 01 7F 0A 21 00"),
        ]);
        let text = recorded(car, |link| {
            let found = argamak::read::faults(&common::psa(), link).unwrap();
            assert!(found.stored.ok && found.permanent.ok);
        });
        assert_eq!(home.found_in(&text), "", "{text}");
    }
}

#[test]
fn an_error_of_the_adapter_is_found_and_silence_is_not() {
    let home = Home::new("first-read-errors");
    let codes = |link| drop(argamak::read::faults(&common::psa(), link));
    for said in [
        "CAN ERROR",
        "<DATA ERROR",
        "BUFFER FULL",
        "STOPPED",
        "UNABLE TO CONNECT",
        "BUS BUSY",
        "LV RESET",
        "ACT ALERT",
        "ERR94",
        "ELM327 v1.5",
        "7E9 02 47 00 00 00 00 00 00\r\r>OK",
        "",
    ] {
        let text = recorded(common::car(&[("07", said)]), codes);
        assert!(!home.found_in(&text).is_empty(), "{said}\n{text}");
    }
    let text = recorded(common::car(&[("0A", "NO DATA"), ("ATSTFF", "?")]), codes);
    assert_eq!(home.found_in(&text), "", "{text}");
    let not_opened = "# not opened: cannot open the adapter: no such port\n";
    assert!(!home.found_in(not_opened).is_empty());
}
