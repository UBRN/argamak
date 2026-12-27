//! The commands that change settings, run as a person would: at a terminal, typing the phrase. The
//! terminal is a pseudo-terminal; no real port is opened.

use argamak::store::Store;
use serde_json::Value;
use serialport::{SerialPort, TTYPort};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const LIGHT_ON: &str = "change zone 2327 welcome_light to on";
const LIGHT_OFF: &str = "change zone 2327 welcome_light to off";

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("argamak-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_argamak"));
        command
            .env("ARGAMAK_STORE", self.0.join("store"))
            .env_remove("ARGAMAK_ZONES_DIR")
            .args(["--profile", "psa-aee2010"])
            .args(args);
        command
    }

    /// Without a terminal, as a program or an assistant runs it.
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).stdin(Stdio::null()).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(&[&["--json"], args].concat());
        let result = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {result}");
        serde_json::from_str(&result).unwrap()
    }

    /// At a terminal, where these lines are typed. Gives the exit status, stdout, and what the
    /// person saw beside it.
    fn typed(&self, args: &[&str], lines: &[&str]) -> (Option<i32>, String, String) {
        let (mut person, terminal) = TTYPort::pair().unwrap();
        let open = || {
            let path = terminal.name().unwrap();
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path);
            Stdio::from(file.unwrap())
        };
        for line in lines {
            person.write_all(format!("{line}\n").as_bytes()).unwrap();
        }
        let mut command = self.command(args);
        let child = command.stdin(open()).stderr(open()).stdout(Stdio::piped());
        let output = child.spawn().unwrap().wait_with_output().unwrap();
        person.set_timeout(Duration::from_millis(200)).unwrap();
        let mut seen = Vec::new();
        let mut buffer = [0u8; 4096];
        while let Ok(read) = person.read(&mut buffer) {
            seen.extend(&buffer[..read]);
        }
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (output.status.code(), text(&output.stdout), text(&seen))
    }

    fn plan(&self, value: &str) -> String {
        let plan = self.json(&["plan", "bsi", "2327", "welcome_light", value]);
        assert_eq!(plan["source"], "simulator");
        plan["plan"].as_str().unwrap().to_owned()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_person_plans_applies_and_undoes() {
    let home = Home::new("person");
    let text = home.run(&["plan", "bsi", "2327", "welcome_light", "on"]);
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    for part in [
        "source: simulator",
        "off -> on",
        "00 -> 01",
        "argamak apply bsi-",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let plan = home.plan("on");
    let (code, out, seen) = home.typed(&["apply", &plan], &[LIGHT_ON]);
    assert_eq!(code, Some(0), "{out}{seen}");
    assert!(
        out.contains("source: simulator") && out.contains("verified"),
        "{out}"
    );
    // The person sees what will change and what cannot be promised, before typing.
    for part in ["off -> on", LIGHT_ON, "cannot repair a unit"] {
        assert!(seen.contains(part), "{part}: {seen}");
    }
    let (code, out, _) = home.typed(&["--json", "undo"], &[LIGHT_OFF]);
    let undone: Value = serde_json::from_str(&out).expect("stdout holds only the result");
    assert_eq!((code, &undone["state"]), (Some(0), &"verified".into()));
}

#[test]
fn the_wrong_phrase_or_none_changes_nothing() {
    let home = Home::new("wrong");
    let plan = home.plan("on");
    for lines in [&["yes"][..], &[""], &[LIGHT_OFF]] {
        let (code, out, seen) = home.typed(&["apply", &plan], lines);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{lines:?} {seen}");
    }
    let (code, _, _) = home.typed(&["apply", &plan], &[LIGHT_ON]);
    assert_eq!(code, Some(0), "the plan was still good");
}

#[test]
fn a_program_cannot_apply_undo_restore_or_recover() {
    let home = Home::new("program");
    let plan = home.plan("on");
    let snapshot = plan.strip_suffix("-2327").unwrap();
    for args in [
        &["apply", &plan][..],
        &["undo"],
        &["restore", snapshot],
        &["recover"],
    ] {
        let output = home.run(args);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(errors.contains("a person at a terminal"), "{errors}");
        // Typing into a pipe is no terminal either.
        let mut piped = home.command(args);
        let piped = piped
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut piped = piped.spawn().unwrap();
        let _ = writeln!(piped.stdin.take().unwrap(), "{LIGHT_ON}");
        assert_eq!(
            piped.wait_with_output().unwrap().status.code(),
            Some(1),
            "{args:?}"
        );
    }
    let same = home.json(&["plan", "bsi", "2327", "welcome_light", "on"]);
    assert_eq!(same["old_choice"], "off", "nothing was changed");
}

#[test]
fn a_real_adapter_is_refused_with_an_explanation() {
    let home = Home::new("vehicle");
    let port = ["--port", "/dev/argamak-no-such-port"];
    for args in [
        &["plan", "bsi", "2327", "welcome_light", "on"][..],
        &["plan-restore", "bsi", "2327", "--from", "x"],
        &["apply", "x"],
        &["undo"],
        &["restore", "x"],
        &["recover"],
    ] {
        let (code, out, seen) = home.typed(&[&port, args].concat(), &[LIGHT_ON]);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{args:?}: {seen}");
        assert!(seen.contains("simulator only"), "{args:?}: {seen}");
        assert!(!seen.contains("cannot open"), "{args:?}: {seen}");
    }
    assert!(!home.0.join("store").exists(), "nothing was kept either");
}

#[test]
fn a_person_finds_a_snapshot_and_restores_it() {
    let home = Home::new("restore");
    let plan = home.plan("on");
    assert_eq!(home.typed(&["apply", &plan], &[LIGHT_ON]).0, Some(0));
    let list = home.json(&["restore"]);
    let original = list["snapshots"][0]["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(list["snapshots"][0]["original"], true);

    let back = home.json(&["plan-restore", "bsi", "2327", "--from", &original]);
    assert_eq!(back["new_bytes"], "00");
    let phrase = "change zone 2327 to 00";
    let (code, out, seen) = home.typed(&["restore", &original], &[phrase]);
    assert_eq!(code, Some(0), "{out}{seen}");
    assert!(
        seen.contains("2327") && out.contains("verified"),
        "{out}{seen}"
    );

    // Nothing differs any more, and a file from `backup` is not a snapshot.
    let (code, out, _) = home.typed(&["restore", &original], &[]);
    assert_eq!(code, Some(0));
    assert!(out.contains("no zone"), "{out}");
    let file = home.run(&["plan-restore", "bsi", "2327", "--from", "./backup.json"]);
    let errors = String::from_utf8_lossy(&file.stderr);
    assert!(
        errors.contains("snapshot") && errors.contains("serial number"),
        "{errors}"
    );
}

#[test]
fn a_command_without_a_car_family_says_how_to_name_one() {
    let home = Home::new("no-profile");
    let mut command = Command::new(env!("CARGO_BIN_EXE_argamak"));
    let command = command.env("ARGAMAK_STORE", home.0.join("store"));
    let output = command
        .args(["plan", "bsi", "2327", "welcome_light", "on"])
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        errors.contains("--profile") && errors.contains("argamak profiles"),
        "{errors}"
    );
}

#[test]
fn recover_with_nothing_open_says_so() {
    let home = Home::new("recover");
    home.plan("on");
    let (code, out, _) = home.typed(&["recover"], &[]);
    assert_eq!(code, Some(0));
    assert!(out.contains("no change is open"), "{out}");
}

#[test]
fn recover_closes_a_torn_journal_line_when_a_person_says_so() {
    let home = Home::new("torn");
    home.plan("on");
    let journal = home.0.join("store/first/journal.log");
    std::fs::write(&journal, b"0123 cut off").unwrap();
    let refused = home.run(&["plan", "bsi", "2327", "welcome_light", "on"]);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("run recover"));
    let (code, _, seen) = home.typed(&["recover"], &["close the damaged lines as unknown"]);
    assert_eq!(code, Some(0), "{seen}");
    home.plan("on");
}

/// A change that was written down, and then the program was gone.
fn interrupted(home: &Home) -> String {
    let name = home.plan("on");
    let store = home.0.join("store");
    let open = Store::open(&store.join("first"), &store.join("second"));
    let mut open = open.ok().unwrap();
    let plan = open.load_plan(&name).ok().unwrap();
    open.begin(&plan).ok().unwrap();
    plan.snapshot
}

#[test]
fn an_interrupted_change_is_settled_by_looking_at_the_unit() {
    let home = Home::new("interrupted");
    interrupted(&home);
    let refused = home.run(&["plan", "bsi", "2327", "welcome_light", "on"]);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("run recover"));
    let (code, out, _) = home.typed(&["recover"], &["yes"]);
    assert_eq!((code, out.as_str()), (Some(1), ""));
    let (code, out, seen) = home.typed(&["--json", "recover"], &["recover zone 2327"]);
    let settled: Value = serde_json::from_str(&out).expect("stdout holds only the result");
    assert_eq!(
        (code, &settled["state"]),
        (Some(0), &"not changed".into()),
        "{seen}"
    );
    assert!(
        seen.contains("off -> on") && seen.contains("nothing is written"),
        "{seen}"
    );
    home.plan("on");
}

#[test]
fn a_change_without_its_snapshot_is_closed_on_a_persons_word() {
    let home = Home::new("lost-snapshot");
    let snapshot = interrupted(&home);
    for side in ["first", "second"] {
        let copy = home.0.join(format!("store/{side}/{snapshot}.snapshot"));
        std::fs::remove_file(copy).unwrap();
    }
    let phrases = ["recover zone 2327", "close zone 2327 as unknown"];
    let (code, out, seen) = home.typed(&["--json", "recover"], &phrases);
    // Without the snapshot nobody can compare the codes, so a part is missing.
    assert_eq!(code, Some(3), "{seen}");
    let closed: Value = serde_json::from_str(&out).expect("stdout holds only the result");
    assert_eq!(closed["state"], "closed without proof");
    assert!(closed["new_fault_codes"].is_null() && closed["fault_codes_unknown"].is_string());
    assert!(seen.contains("holds the old value"), "{seen}");
    home.plan("on");
}

#[test]
fn a_mistyped_phrase_does_not_lead_to_closing_without_proof() {
    let home = Home::new("typo");
    let snapshot = interrupted(&home);
    for side in ["first", "second"] {
        let copy = home.0.join(format!("store/{side}/{snapshot}.snapshot"));
        std::fs::remove_file(copy).unwrap();
    }
    let phrases = ["recover zone 2372", "close zone 2327 as unknown"];
    let (code, out, seen) = home.typed(&["recover"], &phrases);
    assert_eq!((code, out.as_str()), (Some(1), ""), "{seen}");
    let refused = home.run(&["plan", "bsi", "2327", "welcome_light", "on"]);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("run recover"));
}

#[test]
fn a_plan_file_cannot_send_control_codes_to_the_terminal() {
    let home = Home::new("control-codes");
    let plan = home.plan("on");
    let file = home.0.join(format!("store/first/plans/{plan}.plan"));
    let text = std::fs::read_to_string(&file).unwrap();
    let spoiled = text.replace("\"welcome_light\"", "\"\\u001b[2Jwelcome\\u202e_light\"");
    assert_ne!(text, spoiled);
    std::fs::write(&file, spoiled).unwrap();
    let (code, _, seen) = home.typed(&["apply", &plan], &[LIGHT_ON]);
    assert_eq!(code, Some(1));
    assert!(
        !seen.contains('\u{1b}') && !seen.contains('\u{202e}'),
        "{seen:?}"
    );
}

#[test]
fn a_snapshot_without_a_good_copy_is_named_in_the_list() {
    let home = Home::new("damaged-list");
    home.plan("on");
    let list = home.json(&["restore"]);
    let name = list["snapshots"][0]["snapshot"].as_str().unwrap();
    for copy in ["first", "second"] {
        let file = home
            .0
            .join("store")
            .join(copy)
            .join(format!("{name}.snapshot"));
        std::fs::write(file, "damaged").unwrap();
    }
    let output = home.run(&["restore"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains(name) && text.contains("no good copy"),
        "{text}"
    );
    let list = home.json(&["restore"]);
    assert_eq!(list["snapshots"].as_array().unwrap().len(), 0);
    assert_eq!(list["damaged"][0], name);
}

#[test]
fn what_recover_settled_is_told_even_when_the_next_question_is_left() {
    let home = Home::new("half");
    let plan = home.plan("on");
    home.typed(&["apply", &plan], &[LIGHT_ON]);
    // As after a power cut: the end of the change is missing, and a later line is torn.
    for copy in ["first", "second"] {
        let file = home.0.join("store").join(copy).join("journal.log");
        let text = std::fs::read_to_string(&file).unwrap();
        let begin = text.lines().find(|line| line.contains("Begin")).unwrap();
        std::fs::write(&file, format!("{begin}\ntorn")).unwrap();
    }
    let (code, out, _) = home.typed(&["recover"], &["recover zone 2327", ""]);
    assert!(
        out.contains("holds the new value") && out.contains("verified"),
        "{out}"
    );
    assert!(out.contains("nothing was typed"), "{out}");
    assert_eq!(code, Some(3));
}

#[test]
fn a_store_file_that_is_no_file_does_not_hang_the_program() {
    let home = Home::new("pipe");
    home.plan("on");
    let pipe = home.0.join("store/simulator.json");
    let _ = std::fs::remove_file(&pipe);
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let output = home.run(&["dtc"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1));
    assert!(error.contains("not a file"), "{error}");
}
