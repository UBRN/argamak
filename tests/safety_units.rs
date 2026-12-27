//! Brakes, airbag and steering: before one of them is asked, the person hears how it is read.

mod common;

use common::Desk;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// What the program says beside its result.
fn said(desk: &Desk, args: &[&str]) -> (String, String) {
    let output = desk.run(&[&["--profile", "psa-aee2010"], args].concat());
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&output.stdout), text(&output.stderr))
}

fn assert_told(text: &str, unit: &str) {
    let line = text.lines().find(|line| line.starts_with(unit));
    let line = line.unwrap_or_else(|| panic!("nothing is said about {unit}: {text:?}"));
    assert!(
        line.contains("twice at most") && line.contains("never in a special session"),
        "{line}"
    );
}

#[test]
fn a_person_is_told_how_a_unit_for_safety_is_read() {
    let desk = Desk::new("told");
    for args in [
        &["dtc", "--module", "abs"][..],
        &["--json", "dtc", "--module", "ABS"],
        &["report", "--module", "abs"],
        &["full-read", "--out", "full.json", "--module", "abs"],
    ] {
        let (result, beside) = said(&desk, args);
        assert_told(&beside, "abs");
        assert!(!result.contains("twice at most"), "{result}");
        assert!(!beside.contains("airbag"), "{beside}");
    }
    // Each one that is named, and once however often it is.
    let (_, beside) = said(
        &desk,
        &[
            "report", "--module", "airbag", "--module", "steering", "--module", "airbag",
        ],
    );
    assert_told(&beside, "airbag");
    assert_told(&beside, "steering");
    assert_eq!(beside.matches("twice at most").count(), 2, "{beside}");
}

#[test]
fn it_is_said_before_the_adapter_is_opened() {
    let desk = Desk::new("told-first");
    for args in [
        &["dtc", "--module", "airbag"][..],
        &["report", "--module", "airbag"],
        &["full-read", "--out", "full.json", "--module", "airbag"],
    ] {
        // No such port exists, so nothing can be opened.
        let port = ["--port", "/dev/argamak-no-such-port"];
        let (_, beside) = said(&desk, &[&port[..], args].concat());
        assert_told(&beside, "airbag");
        let told = beside.find("twice at most").unwrap();
        assert!(told < beside.find("error: ").unwrap(), "{beside}");
    }
}

#[test]
fn nothing_is_said_about_other_units() {
    let desk = Desk::new("not-told");
    for args in [
        &["dtc"][..],
        &["dtc", "--module", "bsi"],
        &["report", "--module", "ivi"],
        &["dtc", "--module", "nonsense"],
    ] {
        let (_, beside) = said(&desk, args);
        assert!(!beside.contains("special session"), "{args:?}: {beside}");
    }
}

/// The description of a tool as a client of the server sees it.
fn description(desk: &Desk, profile: &str, tool: &str) -> String {
    let mut server = Command::new(env!("CARGO_BIN_EXE_argamak"))
        .env("ARGAMAK_STORE", desk.0.join("store"))
        .args(["mcp", "--profile", profile])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}});
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    let lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut answers = lines.map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    let list = answers.find(|answer| answer["id"] == 2).unwrap();
    drop(input);
    server.wait().unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    let found = tools.iter().find(|one| one["name"] == tool).unwrap();
    found["description"].as_str().unwrap().to_owned()
}

#[test]
fn a_client_is_told_in_the_description_of_the_tool() {
    let desk = Desk::new("told-client");
    let text = description(&desk, "psa-aee2010", "read_faults");
    for words in [
        "abs, airbag, steering",
        "twice at most",
        "never in a special session",
        "person",
    ] {
        assert!(text.contains(words), "{words}: {text}");
    }
    // A profile without such a unit has nothing to say about it.
    let text = description(&desk, "generic-obd", "read_faults");
    assert!(!text.contains("special session"), "{text}");
}
