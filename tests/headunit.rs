//! The head unit check: what the report of a person's head unit gives, and what never comes out of
//! it. Every report here is invented.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The records of a head unit that has nothing against it.
const GOOD: [(&str, &str, &str); 14] = [
    ("machine", "ok", "armv7l"),
    (
        "cpu_features",
        "ok",
        "half thumb fastmult vfp edsp neon vfpv3 tls",
    ),
    ("kernel", "ok", "3.12.25"),
    ("usb", "ok", ""),
    ("i2c0", "ok", ""),
    ("ncm", "absent", ""),
    ("tun", "ok", ""),
    ("libc", "ok", "2.15"),
    ("software", "ok", "201811011230"),
    ("wifi", "absent", ""),
    ("apple_rule", "ok", ""),
    ("root_mode", "ok", "ro"),
    ("free_system_kb", "ok", "51200"),
    ("free_data_kb", "ok", "409600"),
];
const VIN: &str = "WBA3A5C59DF123456";

type Record = (String, String, String);

fn good() -> Vec<Record> {
    let owned = |(key, status, value): &(&str, &str, &str)| {
        (key.to_string(), status.to_string(), value.to_string())
    };
    GOOD.iter().map(owned).collect()
}

fn text(records: &[Record]) -> String {
    let lines: String = records
        .iter()
        .map(|(key, status, value)| format!("{key}\t{status}\t{value}\n"))
        .collect();
    format!("argamak-headunit-report 1\n{lines}end {}\n", records.len())
}

/// The good report with one record replaced, or added.
fn with(key: &str, status: &str, value: &str) -> Vec<Record> {
    let mut records = good();
    let new = (key.to_string(), status.to_string(), value.to_string());
    match records.iter_mut().find(|record| record.0 == key) {
        Some(record) => *record = new,
        None => records.push(new),
    }
    records
}

fn without(key: &str) -> Vec<Record> {
    let mut records = good();
    records.retain(|record| record.0 != key);
    records
}

fn argamak(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_argamak"))
        .env_remove("ARGAMAK_ZONES_DIR")
        .env(
            "ARGAMAK_STORE",
            std::env::temp_dir().join("argamak-no-such-store"),
        )
        .args(args)
        .output()
        .unwrap()
}

fn said(output: &Output) -> String {
    let both = [&output.stdout[..], &output.stderr[..]].concat();
    String::from_utf8_lossy(&both).into_owned()
}

struct File {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

fn file(content: impl AsRef<[u8]>) -> File {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.txt");
    std::fs::write(&path, content).unwrap();
    File { _dir: dir, path }
}

fn check(path: &Path, more: &[&str]) -> Output {
    let path = path.to_str().unwrap();
    argamak(&[&["--profile", "bmw-fg", "headunit", "check", path], more].concat())
}

/// The exit status and the result as JSON, asked with the name of the right unit.
fn judged(content: &str) -> (i32, Value) {
    named(content, "HU_ENTRYNAV2")
}

fn named(content: &str, unit: &str) -> (i32, Value) {
    let output = check(&file(content).path, &["--unit", unit, "--json"]);
    let value = serde_json::from_slice(&output.stdout);
    let value = value.unwrap_or_else(|e| panic!("{e}: {}", said(&output)));
    (output.status.code().unwrap(), value)
}

fn result_of<'a>(result: &'a Value, name: &str) -> &'a Value {
    let checks = result["checks"].as_array().unwrap();
    checks.iter().find(|one| one["name"] == name).unwrap()
}

fn information<'a>(result: &'a Value, name: &str) -> &'a Value {
    let all = result["information"].as_array().unwrap();
    all.iter().find(|one| one["name"] == name).unwrap()
}

fn no_promise(text: &str) {
    let text = text.to_lowercase();
    assert!(
        !text.contains("works") && !text.contains("compatible"),
        "{text}"
    );
}

#[test]
fn a_whole_report_with_the_right_name_shows_no_obstacle_and_promises_nothing() {
    let report = file(text(&good()));
    for profile in ["bmw-fg", "mini-f"] {
        let path = report.path.to_str().unwrap();
        let args = ["--profile", profile, "headunit", "check", path];
        let output = argamak(&[&args[..], &["--unit", "HU_ENTRYNAV2"]].concat());
        assert_eq!(output.status.code(), Some(0), "{}", said(&output));
        let shown = said(&output);
        assert!(shown.starts_with("source: file\n"), "{shown}");
        assert!(shown.contains("result: no_obstacle_found"), "{shown}");
        assert!(shown.contains("not checked:"), "{shown}");
        no_promise(&shown);
    }
    let (code, result) = judged(&text(&good()));
    assert_eq!((code, &result["source"]), (0, &Value::from("file")));
    assert_eq!(result["profile"], "bmw-fg");
    assert_eq!(result["verdict"], "no_obstacle_found");
    let names: Vec<&str> = result["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["name"].as_str().unwrap())
        .collect();
    let wanted = [
        "unit",
        "machine",
        "cpu_features",
        "kernel",
        "usb",
        "i2c0",
        "network",
    ];
    assert_eq!(names, wanted);
    let not_checked = result["not_checked"].to_string();
    for part in ["chip", "gear", "root", "sound", "software"] {
        assert!(not_checked.contains(part), "{part}: {not_checked}");
    }
    no_promise(&result.to_string());
}

#[test]
fn without_a_name_the_result_is_unknown_and_says_where_to_read_it() {
    let report = file(text(&good()));
    for more in [&["--json"][..], &["--unit", "", "--json"]] {
        let output = check(&report.path, more);
        assert_eq!(output.status.code(), Some(3), "{}", said(&output));
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["verdict"], "unknown");
        let unit = result_of(&result, "unit");
        assert_eq!(unit["result"], "unknown");
        let reason = unit["reason"].as_str().unwrap();
        assert!(
            reason.contains("diagnostic tool") && reason.contains("--unit"),
            "{reason}"
        );
    }
}

#[test]
fn another_head_unit_is_not_possible() {
    let (code, result) = named(&text(&good()), "HU_NBT");
    assert_eq!(
        (code, &result["verdict"]),
        (0, &Value::from("not_possible"))
    );
    assert_eq!(result_of(&result, "unit")["result"], "obstacle");
    assert_eq!(
        named(&text(&good()), "hu_entrynav2").1["verdict"],
        "no_obstacle_found"
    );
}

#[test]
fn each_required_value_is_judged_and_what_is_not_known_is_never_absent() {
    let cases = [
        ("machine", "ok", "aarch64", "machine", "obstacle"),
        ("machine", "absent", "", "machine", "unknown"),
        ("machine", "failed", "", "machine", "unknown"),
        ("machine", "ok", "", "machine", "unknown"),
        (
            "cpu_features",
            "ok",
            "half vfp edsp",
            "cpu_features",
            "obstacle",
        ),
        (
            "cpu_features",
            "ok",
            "vfpv3x neon",
            "cpu_features",
            "obstacle",
        ),
        (
            "cpu_features",
            "ok",
            "half thumb",
            "cpu_features",
            "obstacle",
        ),
        ("cpu_features", "ok", "vfpv3x", "cpu_features", "unknown"),
        (
            "cpu_features",
            "ok",
            "VFPV3 NEON",
            "cpu_features",
            "unknown",
        ),
        (
            "cpu_features",
            "ok",
            "vfpv3,neon",
            "cpu_features",
            "unknown",
        ),
        ("cpu_features", "ok", "?", "cpu_features", "unknown"),
        ("machine", "ok", "x86_64", "machine", "obstacle"),
        ("machine", "ok", "armv6l", "machine", "obstacle"),
        ("machine", "ok", "i686", "machine", "obstacle"),
        ("machine", "ok", "ppc", "machine", "obstacle"),
        ("machine", "ok", "mips", "machine", "obstacle"),
        ("machine", "ok", "?", "machine", "unknown"),
        ("machine", "ok", "unknown", "machine", "unknown"),
        ("machine", "ok", "armv7l armv7l", "machine", "unknown"),
        ("machine", "ok", "ARMV7L", "machine", "unknown"),
        ("kernel", "ok", "+3.2", "kernel", "unknown"),
        ("kernel", "ok", "3.+2", "kernel", "unknown"),
        ("kernel", "ok", "v3.12", "kernel", "unknown"),
        ("kernel", "ok", "3.2 2.6.32", "kernel", "unknown"),
        ("kernel", "ok", "2.6.32 (3.2)", "kernel", "unknown"),
        ("cpu_features", "ok", "vfp vfpv3d16", "cpu_features", "ok"),
        ("cpu_features", "ok", "vfpv4", "cpu_features", "ok"),
        ("cpu_features", "absent", "", "cpu_features", "unknown"),
        ("kernel", "ok", "2.6.39", "kernel", "obstacle"),
        ("kernel", "ok", "3.1.10", "kernel", "obstacle"),
        ("kernel", "ok", "3.2", "kernel", "ok"),
        ("kernel", "ok", "3.2-rc1", "kernel", "ok"),
        ("kernel", "ok", "4.14.0+", "kernel", "ok"),
        ("kernel", "ok", "abc", "kernel", "unknown"),
        ("kernel", "ok", "3", "kernel", "unknown"),
        (
            "kernel",
            "ok",
            "99999999999999999999.1",
            "kernel",
            "unknown",
        ),
        ("usb", "absent", "", "usb", "obstacle"),
        ("usb", "failed", "", "usb", "unknown"),
        ("i2c0", "absent", "", "i2c0", "obstacle"),
        ("i2c0", "failed", "", "i2c0", "unknown"),
    ];
    for (key, status, value, name, wanted) in cases {
        let (code, result) = judged(&text(&with(key, status, value)));
        assert_eq!(
            result_of(&result, name)["result"],
            wanted,
            "{key} {status} {value}"
        );
        let expected = match wanted {
            "ok" => (0, "no_obstacle_found"),
            "obstacle" => (0, "not_possible"),
            _ => (3, "unknown"),
        };
        assert_eq!(
            (code, result["verdict"].as_str().unwrap()),
            expected,
            "{key} {value}"
        );
    }
    for key in ["machine", "cpu_features", "kernel", "usb", "i2c0"] {
        let (code, result) = judged(&text(&without(key)));
        assert_eq!(
            (code, &result["verdict"]),
            (3, &Value::from("unknown")),
            "{key}"
        );
        assert_eq!(result_of(&result, key)["result"], "unknown", "{key}");
    }
}

#[test]
fn one_way_to_a_network_is_enough_and_both_have_to_be_gone_to_be_an_obstacle() {
    let cases = [
        (Some("ok"), Some("ok"), "ok"),
        (Some("ok"), Some("absent"), "ok"),
        (Some("absent"), Some("ok"), "ok"),
        (Some("ok"), Some("failed"), "ok"),
        (None, Some("ok"), "ok"),
        (Some("absent"), Some("absent"), "obstacle"),
        (Some("absent"), Some("failed"), "unknown"),
        (Some("failed"), Some("absent"), "unknown"),
        (Some("absent"), None, "unknown"),
        (None, None, "unknown"),
    ];
    for (ncm, tun, wanted) in cases {
        let mut records = good();
        records.retain(|record| record.0 != "ncm" && record.0 != "tun");
        for (key, status) in [("ncm", ncm), ("tun", tun)] {
            let record = status.map(|status| (key.into(), status.into(), String::new()));
            records.extend(record);
        }
        let (_, result) = judged(&text(&records));
        assert_eq!(
            result_of(&result, "network")["result"],
            wanted,
            "{ncm:?} {tun:?}"
        );
    }
}

#[test]
fn information_is_told_and_decides_nothing() {
    let note = |records: &[Record], name: &str| {
        let (code, result) = judged(&text(records));
        assert_eq!(
            (code, &result["verdict"]),
            (0, &Value::from("no_obstacle_found"))
        );
        information(&result, name)["note"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(note(&good(), "libc").contains("static program and a bridge"));
    assert!(!note(&with("libc", "ok", "2.17"), "libc").contains("bridge"));
    assert!(!note(&with("libc", "failed", ""), "libc").contains("bridge"));
    assert!(note(&good(), "wifi").contains("by cable only"));
    assert!(!note(&with("wifi", "ok", ""), "wifi").contains("by cable only"));
    assert!(note(&with("wifi", "failed", ""), "wifi").contains("not known"));
    for (key, ..) in GOOD.iter().skip(7) {
        note(&without(key), key);
        note(&with(key, "failed", ""), key);
    }
    let (_, result) = judged(&text(&good()));
    assert_eq!(information(&result, "software")["value"], "201811011230");
    assert_eq!(information(&result, "root_mode")["value"], "ro");
}

#[test]
fn a_report_that_is_cut_off_is_never_clear_and_never_makes_up_an_obstacle() {
    let whole = text(&good());
    let header = "argamak-headunit-report 1".len();
    // Without its last line break a report is still whole.
    for end in 0..whole.len() - 1 {
        let output = check(
            &file(&whole[..end]).path,
            &["--unit", "HU_ENTRYNAV2", "--json"],
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        if end < header {
            assert_eq!(output.status.code(), Some(1), "{end}: {}", said(&output));
            continue;
        }
        assert_eq!(output.status.code(), Some(3), "{end}: {}", said(&output));
        assert_eq!(value["verdict"], "unknown", "{end}");
        assert!(
            value["notes"].to_string().contains("cut off"),
            "{end}: {value}"
        );
    }
    assert_eq!(
        judged(&whole[..whole.len() - 1]).1["verdict"],
        "no_obstacle_found"
    );
    // An obstacle that was read stays one.
    let old = text(&with("kernel", "ok", "2.6.39"));
    let cut = &old[..old.find("usb").unwrap()];
    let (code, result) = judged(cut);
    assert_eq!(
        (code, &result["verdict"]),
        (0, &Value::from("not_possible"))
    );
    assert!(result["notes"].to_string().contains("cut off"));
    for count in ["end 13\n", "end 15\n"] {
        let (code, result) = judged(&whole.replace("end 14\n", count));
        assert_eq!(
            (code, &result["verdict"]),
            (3, &Value::from("unknown")),
            "{count}"
        );
        assert!(result["notes"].to_string().contains("cut off"), "{count}");
    }
}

#[test]
fn line_ends_of_windows_and_keys_of_a_later_version_are_taken() {
    let (code, result) = judged(&text(&good()).replace('\n', "\r\n"));
    assert_eq!(
        (code, &result["verdict"]),
        (0, &Value::from("no_obstacle_found"))
    );
    let (code, result) = judged(&text(&with("colour", "ok", "blue")));
    assert_eq!(
        (code, &result["verdict"]),
        (0, &Value::from("no_obstacle_found"))
    );
    let notes = result["notes"].to_string();
    assert!(
        notes.contains("line 16") && !notes.contains("blue"),
        "{notes}"
    );
    assert_eq!(judged(&format!("{}\n\n", text(&good()))).0, 0);
}

#[test]
fn a_file_that_cannot_be_used_is_an_error_that_says_what_to_do() {
    let whole = text(&good());
    let long = text(&with("software", "ok", &"x ".repeat(513)));
    let large = format!("{whole}{}", "\n".repeat(64 * 1024));
    let line = |from: &str, to: &str| whole.replacen(from, to, 1);
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (large.into_bytes(), "64 KiB"),
        (vec![0xFF, 0xFE, b'a'], "UTF-8"),
        (Vec::new(), "not a report"),
        (b"hello\nend 0\n".to_vec(), "not a report"),
        (line("report 1", "report 2").into_bytes(), "update argamak"),
        (line("usb\tok\t", "usb ok").into_bytes(), "line 5"),
        (line("usb\tok\t", "usb\tok\t\textra").into_bytes(), "line 5"),
        (line("usb\tok\t", "usb\tyes\t").into_bytes(), "line 5"),
        (line("usb\tok\t", "\tok\t").into_bytes(), "line 5"),
        (line("usb\tok\t", "usb\tabsent\t1").into_bytes(), "line 5"),
        (line("usb\tok\t", "").into_bytes(), "line 5"),
        (format!("{whole}usb\tok\t\n").into_bytes(), "line 17"),
        (format!("{whole}usb").into_bytes(), "line 17"),
        (long.into_bytes(), "line 10"),
        (line("i2c0", "usb").into_bytes(), "line 6"),
    ];
    for (content, wanted) in cases {
        let output = check(&file(&content).path, &["--json"]);
        assert_eq!(output.status.code(), Some(1), "{wanted}: {}", said(&output));
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["source"], "file", "{wanted}");
        let message = error["error"].as_str().unwrap();
        assert!(message.contains(wanted), "{wanted}: {message}");
        assert!(
            message.contains("collect") || message.contains("update"),
            "{message}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    for path in [dir.path().join("none.txt"), dir.path().to_owned()] {
        let output = check(&path, &[]);
        assert_eq!(output.status.code(), Some(1), "{path:?}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            message.starts_with("error: ") && message.lines().count() == 1,
            "{message}"
        );
        assert!(message.contains("headunit collect"), "{message}");
    }
    // A value of exactly the longest length is taken.
    assert_eq!(
        judged(&text(&with("software", "ok", &"x ".repeat(512)))).0,
        0
    );
}

#[test]
fn identity_data_never_comes_out() {
    let private = [
        VIN,
        "wba3a5c59df123456",
        "WBA 3A5C59 DF123456",
        "00:1A:2B:3C:4D:5E",
        "00-1a-2b-3c-4d-5e",
        "001A2B3C4D5E",
        "4711081500",
        "SN7G12345678",
    ];
    let mut reports = Vec::new();
    for secret in private {
        for key in [
            "software",
            "kernel",
            "machine",
            "cpu_features",
            "libc",
            "root_mode",
            "free_data_kb",
        ] {
            reports.push(text(&with(key, "ok", &format!("x {secret} y"))));
        }
        reports.push(text(&with(secret, "ok", secret)));
        reports.push(text(&good()).replace("usb\tok\t", &format!("usb\t{secret}\t")));
        reports.push(text(&good()).replace("usb\tok\t", secret));
        reports.push(format!("{secret}\n"));
        let twice = [
            with("a", "ok", ""),
            vec![(secret.into(), "ok".into(), "".into()); 2],
        ]
        .concat();
        reports.push(text(&twice));
    }
    for report in &reports {
        let report = file(report);
        for more in [&["--unit", "HU_ENTRYNAV2"][..], &["--json"]] {
            let shown = said(&check(&report.path, more));
            for secret in private {
                assert!(!shown.contains(secret), "{secret}: {shown}");
            }
        }
    }
    let report = file(text(&good()));
    for secret in private {
        for more in [&[][..], &["--json"]] {
            let shown = said(&check(&report.path, &[&["--unit", secret], more].concat()));
            assert!(!shown.contains(secret), "{secret}: {shown}");
        }
    }
    let (_, result) = judged(&text(&with("software", "ok", VIN)));
    assert_eq!(information(&result, "software")["value"], Value::Null);
    assert!(result["notes"].to_string().contains("hidden"), "{result}");
}

/// The shapes that a list of what to hide did not catch.
#[test]
fn a_value_is_shown_only_in_the_form_that_is_expected_of_it() {
    let secrets = [
        "DF12345",
        "0011.2233.4455",
        "00 1A 2B 3C 4D 5E",
        "AABBCCDDEEFF",
        "W1234567",
        "35-693803-564380-9",
    ];
    let keys = [
        "software",
        "kernel",
        "machine",
        "libc",
        "cpu_features",
        "root_mode",
    ];
    let hidden = |report: &File, unit: &str, secret: &str, what: &str| {
        for more in [&["--unit", unit][..], &["--unit", unit, "--json"]] {
            let shown = said(&check(&report.path, more));
            assert!(!shown.contains(secret), "{secret} in {what}: {shown}");
            assert!(
                shown.contains("hidden, because"),
                "{secret} in {what}: {shown}"
            );
        }
    };
    for secret in secrets {
        for key in keys {
            for value in [secret.to_owned(), format!("3.12.25-{secret}")] {
                let report = file(text(&with(key, "ok", &value)));
                let shown = said(&check(&report.path, &["--unit", "HU_ENTRYNAV2", "--json"]));
                assert!(!shown.contains(secret), "{secret} in {key}: {shown}");
            }
            hidden(
                &file(text(&with(key, "ok", secret))),
                "HU_ENTRYNAV2",
                secret,
                key,
            );
        }
        hidden(&file(text(&good())), secret, secret, "--unit");
    }
}

#[test]
fn each_value_has_the_form_in_which_it_is_shown() {
    let shown = |key: &str, value: &str| {
        let (_, result) = judged(&text(&with(key, "ok", value)));
        let all = [&result["checks"], &result["information"]];
        let all = all.iter().flat_map(|list| list.as_array().unwrap());
        let one: Vec<&Value> = all.filter(|one| one["name"] == key).collect();
        one[0]["value"].as_str().map(str::to_owned)
    };
    let cases = [
        ("software", "202402291259", Some("202402291259")),
        ("software", "201902291200", None),
        ("software", "201813011200", None),
        ("software", "201811012400", None),
        ("software", "201811011260", None),
        ("software", "199912312359", None),
        ("software", "2018110112301", None),
        ("software", "18.11.1", None),
        ("kernel", "3.12.25", Some("3.12.25")),
        ("kernel", "3.12.25-rt40-gabc", Some("3.12.25")),
        ("kernel", "4.14.0+", Some("4.14.0")),
        ("kernel", "123456.7", None),
        ("libc", "2.15", Some("2.15")),
        ("libc", "2.15-custom", None),
        ("machine", "aarch64", Some("aarch64")),
        ("machine", "somebodys_unit", None),
        (
            "cpu_features",
            "half vfpv3 secretword vfpv4",
            Some("vfpv3 vfpv4"),
        ),
        ("cpu_features", "half thumb secretword", None),
        ("root_mode", "rw", Some("rw")),
        ("root_mode", "ro,secretword", None),
        ("free_data_kb", "409600", Some("409600")),
        ("free_data_kb", "12345678901", None),
    ];
    for (key, value, wanted) in cases {
        assert_eq!(shown(key, value).as_deref(), wanted, "{key} {value}");
    }
    let unit = |name: &str| {
        let (_, result) = named(&text(&good()), name);
        result_of(&result, "unit")["value"]
            .as_str()
            .map(str::to_owned)
    };
    assert_eq!(unit("hu_entrynav2").as_deref(), Some("HU_ENTRYNAV2"));
    assert_eq!(unit("HU_NBT_2").as_deref(), Some("HU_NBT_2"));
    for name in [
        "hu_nbt",
        "HU_",
        "NBT",
        "HU_ABCDEFGHIJKLMNOPQRSTU",
        "HU_NBT secret",
    ] {
        assert_eq!(unit(name), None, "{name}");
    }
}

/// A key that only says that something is there has no value. One with a value was edited or is
/// something else.
#[test]
fn a_presence_with_a_value_says_nothing() {
    for value in ["no", "0", "absent", " "] {
        for key in ["usb", "i2c0"] {
            let (code, result) = judged(&text(&with(key, "ok", value)));
            assert_eq!(
                result_of(&result, key)["result"],
                "unknown",
                "{key} {value:?}"
            );
            assert_eq!(code, 3, "{key} {value:?}");
        }
        let (_, result) = judged(&text(&with("tun", "ok", value)));
        assert_eq!(
            result_of(&result, "network")["result"],
            "unknown",
            "{value:?}"
        );
        let mut records = with("ncm", "ok", value);
        records.retain(|record| record.0 != "tun");
        let (_, result) = judged(&text(&records));
        assert_eq!(
            result_of(&result, "network")["result"],
            "unknown",
            "{value:?}"
        );
        for key in ["wifi", "apple_rule"] {
            let (_, result) = judged(&text(&with(key, "ok", value)));
            let note = information(&result, key)["note"].as_str().unwrap();
            assert!(note.contains("not known"), "{key} {value:?}: {note}");
        }
    }
}

#[test]
fn a_profile_without_a_head_unit_says_nothing_of_one() {
    let chosen = |profile: &str| {
        let output = argamak(&["--profile", profile, "--json", "profiles"]);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        value["chosen"].as_object().unwrap().clone()
    };
    assert!(!chosen("psa-aee2010").contains_key("carplay_unit"));
    assert_eq!(chosen("bmw-fg")["carplay_unit"], "HU_ENTRYNAV2");
}

#[test]
fn what_could_forge_a_line_is_shown_as_its_number() {
    let report = file(text(&with("software", "ok", "1\u{1b}[2J\u{202e}2")));
    for more in [&[][..], &["--json"]] {
        let shown = said(&check(&report.path, more));
        assert!(
            !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
            "{shown}"
        );
    }
}

#[test]
fn damaged_reports_end_in_a_result_or_a_reason() {
    let whole = text(&good()).into_bytes();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut dice = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for round in 0..300 {
        let mut bytes = whole.clone();
        for _ in 0..1 + dice(6) {
            let at = dice(bytes.len());
            match dice(5) {
                0 => bytes[at] = dice(256) as u8,
                1 => drop(bytes.remove(at)),
                2 => bytes.insert(at, *b"\t\n\r 0:-\xc3".get(dice(8)).unwrap()),
                3 => bytes.truncate(at.max(1)),
                _ => bytes.extend_from_within(at..),
            }
        }
        let output = check(&file(&bytes).path, &["--unit", "HU_ENTRYNAV2", "--json"]);
        let code = output.status.code();
        assert!(
            matches!(code, Some(0 | 1 | 3)),
            "{round}: {code:?} {bytes:?}"
        );
        assert!(
            !said(&output).contains("mistake in argamak"),
            "{round}: {bytes:?}"
        );
    }
}

#[test]
fn another_car_is_told_that_this_is_for_bmw_and_mini_and_nothing_else_happens() {
    for profile in ["generic-obd", "psa-aee2010", "volvo-spa", "audi-mqb"] {
        // The file is not there, so a message about it would show that it was looked for.
        for action in [&["collect"][..], &["check", "/no/such/report"]] {
            let output = argamak(&[&["--profile", profile, "headunit"], action].concat());
            assert_eq!(output.status.code(), Some(1), "{profile} {action:?}");
            assert!(output.stdout.is_empty(), "{profile} {action:?}");
            let message = String::from_utf8_lossy(&output.stderr);
            for part in ["BMW and MINI", "--profile bmw-fg", "--profile mini-f"] {
                assert!(message.contains(part), "{message}");
            }
        }
    }
}

/// As `diff`, the check of a file opens nothing: it has nothing to record, and an adapter that was
/// named is not looked at.
#[test]
fn the_check_takes_no_recording_and_opens_no_adapter() {
    let report = file(text(&good()));
    let record = report.path.with_file_name("talk.txt");
    let output = check(&report.path, &["--record", record.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        said(&output).contains("--record is for"),
        "{}",
        said(&output)
    );
    assert!(!record.exists());
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "--unit",
        "HU_ENTRYNAV2",
    ];
    let output = check(&report.path, &port);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    assert_eq!(
        argamak(&["--profile", "bmw-fg", "headunit", "check"])
            .status
            .code(),
        Some(2)
    );
}
