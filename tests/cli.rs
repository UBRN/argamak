//! Every command line operation against the simulator.

use serde_json::Value;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    let zones = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/zones");
    // No store there, so the simulated car is as it left the factory.
    let store = std::env::temp_dir().join("argamak-no-such-store");
    Command::new(env!("CARGO_BIN_EXE_argamak"))
        .env("ARGAMAK_ZONES_DIR", zones)
        .env("ARGAMAK_STORE", store)
        .args(args)
        .output()
        .unwrap()
}

fn json(args: &[&str], code: i32) -> Value {
    let output = run(args);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{args:?}: {errors}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn every_command_works() {
    for args in [
        &["--json", "profiles"][..],
        &["--json", "ports"],
        &["--json", "status"],
        &["--json", "dtc"],
        &["--json", "live", "rpm", "coolant_temp", "--samples", "5"],
    ] {
        assert_eq!(json(args, 0)["source"], "simulator", "{args:?}");
    }
    // The simulator has a zone that refuses and one that is silent: status 3.
    let psa = ["--profile", "psa-aee2010", "--json"];
    let zones = json(&[&psa[..], &["zones", "bsi"]].concat(), 3);
    assert_eq!(zones["session"], "extended");
    json(&[&psa[..], &["zones", "bsi", "--zone", "A001"]].concat(), 0);

    let dir = std::env::temp_dir().join(format!("argamak-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.to_str().unwrap();
    let written = json(&[&psa[..], &["backup", "bsi", "--out", out]].concat(), 3);
    let file = written["file"].as_str().unwrap();
    let diff = json(&["diff", file, file, "--json"], 3);
    assert_eq!(diff["changes"], Value::Array(vec![]));

    let text = run(&["dtc"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("source: simulator") && text.contains("stored: P0171"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mistakes_end_with_a_short_error() {
    for args in [
        &["live", "boost"][..],
        &["zones", "bsi"],
        &["--profile", "nope", "status"],
        &["--port", "/dev/argamak-no-such-port", "status"],
        &["diff", "/no/such/a", "/no/such/b"],
    ] {
        let output = run(args);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            errors.starts_with("error: ") && errors.lines().count() == 1,
            "{errors}"
        );
    }
}

#[test]
fn json_errors_are_json_with_a_source() {
    let module = ["--json", "--profile", "psa-aee2010", "zones", "engine"];
    let error = json(&module, 1);
    assert_eq!(error["source"], "simulator");
    assert!(error["error"].as_str().unwrap().contains("unknown module"));
    let port = ["--json", "--port", "/dev/argamak-no-such-port", "status"];
    assert_eq!(json(&port, 1)["source"], "vehicle");
}

#[test]
fn a_note_cannot_add_lines_to_the_output() {
    let dir = std::env::temp_dir().join(format!("argamak-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.json");
    let text = r#"{"argamak_backup": 1, "source": "simulator", "profile": "psa-aee2010",
        "module": "bsi", "time": "2026-01-01T00:00:00Z", "zones": [], "omitted": []}"#;
    std::fs::write(&file, text).unwrap();
    let file = file.to_str().unwrap();
    let output = run(&["--zones-dir", "x\nsource: vehicle", "diff", file, file]);
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        !out.lines().any(|line| line.starts_with("source: vehicle")),
        "{out}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn modules_are_identified_and_give_their_fault_codes() {
    let psa = ["--profile", "psa-aee2010"];
    let with = |args: &[&'static str]| [&psa[..], args].concat();
    let found = json(&with(&["identify", "ivi", "--json"]), 0);
    assert_eq!(found["variant"], "RCC");
    let text = run(&with(&["identify", "ivi"]));
    assert!(String::from_utf8_lossy(&text.stdout).contains("variant: RCC"));

    let zones = json(&with(&["zones", "ivi", "--json"]), 0);
    assert_eq!(zones["definitions"]["chosen_by"], "identification");
    let named = json(
        &with(&["zones", "ivi", "--definitions", "RCC", "--json"]),
        0,
    );
    assert_eq!(named["definitions"]["chosen_by"], "person");

    let faults = json(&with(&["dtc", "--module", "abs", "--json"]), 0);
    assert_eq!(faults["codes"][0]["code"], "C1234-56");
    let text = run(&with(&["dtc", "--module", "abs"]));
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("source: simulator"), "{text}");
    assert!(text.contains("C1234-56: active now, stored"), "{text}");
    assert!(text.contains("U0100-00: stored"), "{text}");
    let none = run(&with(&["dtc", "--module", "airbag"]));
    assert!(String::from_utf8_lossy(&none.stdout).contains("no codes"));

    let volvo = json(&["--profile", "volvo-spa", "identify", "cem", "--json"], 0);
    assert_eq!(volvo["identifiers"][3]["masked"], true);
    let shown = [
        "--profile",
        "volvo-spa",
        "identify",
        "cem",
        "--show-identity",
        "--json",
    ];
    assert_eq!(json(&shown, 0)["identifiers"][3]["masked"], false);

    assert_eq!(
        run(&with(&["dtc", "--module", "engine"])).status.code(),
        Some(1)
    );
    // Both adapters at once is a mistake, seen before anything is touched.
    let both = run(&["--port", "/dev/x", "--ble", "IOS-Vlink", "status"]);
    assert_eq!(both.status.code(), Some(2));
    // Serial ports are listed without looking for Bluetooth devices.
    assert!(json(&["--json", "ports"], 0)["bluetooth_le"].is_null());
}

#[test]
fn a_failed_mcp_start_leaves_stdout_to_the_protocol() {
    for args in [
        &["--json", "--profile", "nope", "mcp"][..],
        &["--json", "mcp"],
    ] {
        // Without a client, the second ends when stdin does.
        let output = run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("error: "));
    }
}

/// The list grows with every car family, and clients cut a long result.
#[test]
fn profiles_are_listed_in_short_and_only_the_chosen_one_in_full() {
    let list = json(&["--json", "--profile", "psa-aee2010", "profiles"], 0);
    let families = list["profiles"].as_array().unwrap();
    let volvo = families.iter().find(|f| f["id"] == "volvo-spa").unwrap();
    assert_eq!(volvo["modules"], serde_json::json!(["cem", "ecm", "tcm"]));
    for family in families {
        assert!(family.to_string().len() < 1000, "{family}");
    }
    assert_eq!(list["chosen"]["id"], "psa-aee2010");
    let kinds = &list["chosen"]["modules"][0]["variants"];
    assert!(kinds.to_string().contains("welcome_light"));

    let text = |args: &[&str]| String::from_utf8(run(args).stdout).unwrap();
    let psa = text(&["--profile", "psa-aee2010", "profiles"]);
    assert!(psa.contains("welcome_light") && psa.contains("modules: cem, ecm, tcm"));
    let any = text(&["profiles"]);
    assert!(!any.contains("welcome_light"));
    assert!(any.contains("argamak --profile ID profiles"), "{any}");
}

/// With nobody left on the error stream the program still ends as it should, and not with a crash.
#[test]
fn an_error_that_nobody_reads_is_still_an_error() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_argamak"))
        .args(["live", "boost"])
        .stderr(writer)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}
