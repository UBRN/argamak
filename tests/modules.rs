//! Manufacturer modules against the simulator: identification, the choice of
//! definitions, fault codes of one module and 29-bit modules.

use argamak::backup;
use argamak::ops::{self, Config, Source};
use argamak::profile;
use argamak::sim::Simulator;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zones")
}

fn config(profile: &str, definitions: Option<&str>) -> Config {
    Config {
        port: None,
        ble: None,
        profile: profile::load(profile).unwrap(),
        zones_dir: Some(fixtures()),
        definitions: definitions.map(str::to_owned),
    }
}

fn psa() -> Config {
    config("psa-aee2010", None)
}

fn volvo() -> Config {
    config("volvo-spa", None)
}

fn car(misbehave: &[(&str, &str)]) -> Box<Simulator> {
    let mut car = Simulator::new();
    for (command, reply) in misbehave {
        car.answer(command, reply);
    }
    Box::new(car)
}

fn logged(misbehave: &[(&str, &str)]) -> (Box<Simulator>, Arc<Mutex<Vec<String>>>) {
    let car = car(misbehave);
    let log = car.log();
    (car, log)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("argamak-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// F080 of 22 bytes with a supplier in bytes 6-7 and a variant in 19-22.
fn f080(supplier: &str, variant: &str) -> String {
    let start = "99 99 99 99 80";
    let middle = "99 99 99 99 80 00 01 FF FF 00 01";
    let data: Vec<String> = format!("62 F0 80 {start} {supplier} {middle} {variant}")
        .split(' ')
        .map(str::to_owned)
        .collect();
    let mut lines = vec![format!("664 10 {:02X} {}", data.len(), data[..6].join(" "))];
    for (index, chunk) in data[6..].chunks(7).enumerate() {
        lines.push(format!("664 2{} {}", index + 1, chunk.join(" ")));
    }
    lines.join("\r")
}

fn zones(config: &Config, car: Box<Simulator>, zone: Option<&str>) -> Result<ops::Zones, String> {
    let plan = ops::plan_zones(config, "ivi", zone)?;
    ops::read_zones(config, car, plan, false)
}

// ---- identification and definitions ---------------------------------------------------------

#[test]
fn the_multimedia_unit_is_identified_before_it_is_decoded() {
    let (car, log) = logged(&[]);
    let read = zones(&psa(), car, None).unwrap();
    let definitions = read.definitions;
    assert_eq!(definitions.file, "RCC.json");
    assert_eq!(definitions.chosen_by, "identification");
    assert_eq!(read.zones[0].fields[0].decoded, Some("Blue".into()));
    let log = log.lock().unwrap();
    let at = |wanted: &str| log.iter().position(|c| c == wanted).unwrap();
    assert!(at("22F080") < at("22A001"), "{log:?}");
}

#[test]
fn identify_reports_the_variant_and_the_raw_bytes() {
    let found = ops::identify(&psa(), car(&[]), "ivi", false).unwrap();
    assert_eq!(found.source, Source::Simulator);
    assert_eq!(found.variant.as_deref(), Some("RCC"));
    assert_eq!(found.identifiers[0].id, "F080");
    assert!(
        found.identifiers[0]
            .raw
            .as_ref()
            .unwrap()
            .ends_with("00 00 04 34")
    );

    for (supplier, variant, name) in [
        ("00 0D", "00 00 31 13", Some("NAC")),
        ("00 0D", "15 86 63 99", Some("NAC")),
        ("00 6E", "00 00 0B 28", Some("IVI")),
        // the variant of one unit with the supplier of another proves nothing
        ("00 0D", "00 00 04 34", None),
        ("00 03", "00 00 99 99", None),
    ] {
        let reply = f080(supplier, variant);
        let found = ops::identify(&psa(), car(&[("22F080", &reply)]), "ivi", false).unwrap();
        assert_eq!(found.variant.as_deref(), name, "{supplier} {variant}");
        assert_eq!(found.variant_reason.is_none(), name.is_some());
    }
}

#[test]
fn an_unknown_unit_is_not_decoded() {
    let reply = f080("00 0D", "00 00 04 34");
    let (car, log) = logged(&[("22F080", &reply)]);
    let error = zones(&psa(), car, None).err().unwrap();
    assert!(error.contains("--definitions"), "{error}");
    assert!(
        error.contains("RCC, NAC, IVI") && error.contains("00 00 04 34"),
        "{error}"
    );
    assert!(!log.lock().unwrap().iter().any(|c| c == "22A001"));
}

#[test]
fn definitions_named_by_the_person_are_used_and_said_to_be_so() {
    let named = config("psa-aee2010", Some("nac"));
    let reply = f080("00 0D", "99 99 99 99");
    let read = zones(&named, car(&[("22F080", &reply)]), Some("A001")).unwrap();
    let definitions = read.definitions;
    assert_eq!(definitions.file, "NAC.json");
    assert_eq!(definitions.chosen_by, "person");

    // Against what the unit says about itself: used, but loudly.
    let read = zones(&named, car(&[]), Some("A001")).unwrap();
    assert!(
        read.notes
            .iter()
            .any(|n| n.contains("identifies itself as RCC"))
    );

    // Even a unit that will not identify itself can be read when named.
    let read = zones(&named, car(&[("22F080", "664 03 7F 22 31")]), Some("A001")).unwrap();
    assert!(read.zones[0].ok);

    let wrong = config("psa-aee2010", Some("SMEG"));
    assert!(ops::plan_zones(&wrong, "ivi", None).is_err_and(|e| e.contains("RCC, NAC, IVI")));
    // Another module still identifies itself.
    let plan = ops::plan_zones(&named, "bsi", Some("A001")).unwrap();
    let read = ops::read_zones(&named, car(&[]), plan, false).unwrap();
    assert_eq!(read.definitions.chosen_by, "identification");

    // A module with one definition file is not affected.
    let mut single = named;
    let bsi = &mut single.profile.modules[0];
    bsi.zone_file = Some("BSI2010.json".into());
    bsi.variants.clear();
    let plan = ops::plan_zones(&single, "bsi", Some("A001")).unwrap();
    let read = ops::read_zones(&single, car(&[]), plan, false).unwrap();
    assert_eq!(read.definitions.chosen_by, "profile");
}

#[test]
fn a_zone_of_another_variant_is_not_read() {
    let (car, log) = logged(&[]);
    // A002 is in the RCC definitions only; a named NAC does not have it.
    let named = config("psa-aee2010", Some("NAC"));
    let error = zones(&named, car, Some("A002")).err().unwrap();
    assert!(error.contains("not in the definitions"), "{error}");
    assert!(!log.lock().unwrap().iter().any(|c| c == "22A002"));
}

#[test]
fn a_backup_records_its_definitions_and_diff_uses_them() {
    let dir = scratch("variants");
    let save = |name: &str, misbehave: &[(&str, &str)]| {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).unwrap();
        backup::save(&psa(), car(misbehave), "ivi", &dir)
            .unwrap()
            .file
    };
    let first = save("a", &[]);
    let second = save("b", &[("22A001", "664 04 62 A0 01 02")]);
    let text = std::fs::read_to_string(&first).unwrap();
    assert!(text.contains("\"definitions\": \"RCC\""), "{text}");
    let diff = backup::diff(&first, &second, Some(&fixtures())).unwrap();
    assert_eq!(
        diff.changes[0].fields[0].after.decoded,
        Some("Amber".into())
    );

    // Without a known variant the change is shown as bytes only.
    let edited = std::fs::read_to_string(&second)
        .unwrap()
        .replace("\"definitions\": \"RCC\"", "\"definitions\": \"NAC\"");
    let third = dir.join("c.json");
    std::fs::write(&third, edited).unwrap();
    let diff = backup::diff(&first, &third, Some(&fixtures())).unwrap();
    assert!(diff.changes[0].fields.is_empty() && !diff.notes.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_included_file_is_read_from_the_checkout_only() {
    let dir = scratch("include");
    std::fs::create_dir_all(dir.join("json")).unwrap();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let write = |include: &str| {
        let text = format!(
            r#"{{"tx_id": "752", "rx_id": "652", "include_zone_object": "{include}",
                "zones": {{"A001": {{"name": "a"}}}}}}"#
        );
        std::fs::write(dir.join("json/BSI2010.json"), text).unwrap();
    };
    std::fs::write(dir.join("data/Ident.json"), r#"{"F080": {"name": "ZA"}}"#).unwrap();
    let profile = profile::load("psa-aee2010").unwrap();
    let module = profile.module("bsi").unwrap();
    let load = || ops::zone_file(Some(&dir), module, "BSI2010.json");

    write("./data/Ident.json");
    assert_eq!(load().unwrap().zones.len(), 2);
    for (include, part) in [
        ("./data/Missing.json", "includes"),
        ("../data/Ident.json", "outside"),
        ("/etc/hosts", "outside"),
    ] {
        write(include);
        assert!(load().is_err_and(|e| e.contains(part)), "{include}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

// ---- fault codes of one module --------------------------------------------------------------

#[test]
fn fault_codes_of_one_module_show_their_status() {
    let (car, log) = logged(&[]);
    let faults = ops::module_faults(&psa(), car, "abs").unwrap();
    assert!(faults.ok, "{:?}", faults.reason);
    assert_eq!(
        (faults.source, faults.status_mask.as_str()),
        (Source::Simulator, "09")
    );
    let codes = faults.codes.unwrap();
    let shown: Vec<_> = codes
        .iter()
        .map(|c| (c.code.as_str(), c.active, c.stored))
        .collect();
    assert_eq!(shown, [("C1234-56", true, true), ("U0100-00", false, true)]);
    let log = log.lock().unwrap();
    for command in ["ATSH 6AD", "ATCRA 68D", "190209"] {
        assert!(log.iter().any(|c| c == command), "{command}: {log:?}");
    }
    // One module: no request went to any other.
    assert_eq!(log.iter().filter(|c| c.starts_with("ATSH")).count(), 1);
}

#[test]
fn an_empty_list_needs_a_complete_answer() {
    let empty = ops::module_faults(&psa(), car(&[]), "airbag").unwrap();
    assert!(empty.ok);
    assert!(empty.codes.unwrap().is_empty());

    for silent in [
        "NO DATA",
        "644 03 7F 19 11",
        "644 03 59 02 09\r645 03 59 02 09",
    ] {
        let outcome = ops::module_faults(&psa(), car(&[("190209", silent)]), "airbag");
        assert!(outcome.is_err(), "{silent}");
    }
    for damaged in [
        "644 02 59 02",                // no availability mask
        "644 05 59 02 09 12 34",       // a record cut off
        "644 07 59 02 09 00 00 00 09", // a code cannot be empty
        "644 10 0B 59 02 09 12 34 56", // second frame missing
    ] {
        let outcome = ops::module_faults(&psa(), car(&[("190209", damaged)]), "airbag");
        let list = outcome.ok().and_then(|f| f.codes);
        assert!(list.is_none(), "{damaged}");
    }
    // A unit that does not report whether codes are stored cannot say "none".
    let partial = [("190209", "644 03 59 02 01")];
    let faults = ops::module_faults(&psa(), car(&partial), "airbag").unwrap();
    assert!(!faults.ok && faults.codes.is_none());
    assert!(faults.reason.unwrap().contains("stored"));
}

#[test]
fn a_module_that_wants_the_extended_session_gets_it_and_leaves_it() {
    let mut car = Box::new(Simulator::new());
    car.answer_first("190209", "652 03 7F 19 7F");
    let log = car.log();
    let faults = ops::module_faults(&psa(), car, "bsi").unwrap();
    assert!(faults.ok);
    let log = log.lock().unwrap();
    let tail: Vec<&str> = log
        .iter()
        .skip_while(|c| *c != "190209")
        .map(String::as_str)
        .collect();
    assert_eq!(tail, ["190209", "1003", "190209", "1001"]);
}

#[test]
fn codes_are_offered_only_where_the_profile_says_so() {
    for (profile, module) in [
        ("volvo-spa", "cem"),
        ("psa-aee2010", "engine"),
        ("generic-obd", "abs"),
    ] {
        let (car, log) = logged(&[]);
        assert!(ops::module_faults(&config(profile, None), car, module).is_err());
        assert!(log.lock().unwrap().is_empty(), "{profile} {module}");
    }
    // Safety modules have no zones to read and are not planned for.
    assert!(ops::plan_zones(&psa(), "abs", None).is_err());
}

// ---- 29-bit modules --------------------------------------------------------------------------

#[test]
fn a_29_bit_module_is_addressed_with_fixed_commands_and_identified() {
    let (car, log) = logged(&[]);
    let found = ops::identify(&volvo(), car, "cem", false).unwrap();
    assert!(found.complete, "{:?}", found.notes);
    let ids: Vec<&str> = found.identifiers.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["F120", "F12A", "F12E", "F18C"]);
    let serial = &found.identifiers[3];
    assert!(serial.masked && serial.raw.is_none());
    assert!(found.identifiers[0].raw.is_some());
    let log = log.lock().unwrap();
    for command in [
        "ATSP7",
        "ATSH D01A01",
        "ATCP 1D",
        "ATCRA 1F402E80",
        "ATFCSH 1DD01A01",
        "ATFCSD 300000",
        "ATFCSM 1",
    ] {
        assert!(log.iter().any(|c| c == command), "{command}: {log:?}");
    }
    let requests: Vec<&String> = log.iter().filter(|c| !c.starts_with("AT")).collect();
    assert_eq!(requests, ["22F120", "22F12A", "22F12E", "22F18C"]);
}

#[test]
fn a_29_bit_reply_may_show_its_identifier_in_one_piece() {
    let reply = [("22F120", "1F402E80 05 62 F1 20 41 42")];
    let found = ops::identify(&volvo(), car(&reply), "cem", false).unwrap();
    assert_eq!(found.identifiers[0].raw.as_deref(), Some("41 42"));
    // ... and a reply from another module is not this module's.
    let other = [("22F120", "1E C6 0E 80 05 62 F1 20 41 42")];
    let found = ops::identify(&volvo(), car(&other), "cem", false).unwrap();
    assert!(!found.identifiers[0].ok);
}

#[test]
fn volvo_modules_offer_no_zone_reads() {
    for module in ["cem", "ecm", "tcm"] {
        assert!(ops::plan_zones(&volvo(), module, Some("F106")).is_err());
        let found = ops::identify(&volvo(), car(&[]), module, false).unwrap();
        assert!(found.complete, "{module}: {:?}", found.notes);
    }
}

#[test]
fn identity_identifiers_named_by_the_reports_are_masked() {
    for did in [0xF114, 0xEDA0, 0xED20, 0xF13F, 0x0004, 0xF190, 0xF18C] {
        assert!(argamak::zones::is_identification(did), "{did:04X}");
    }
    for did in [0xF113, 0xF115, 0xF120, 0xF080] {
        assert!(!argamak::zones::is_identification(did), "{did:04X}");
    }
}

// ---- a backup that can serve as a snapshot ---------------------------------------------------

#[test]
fn a_backup_records_version_identification_and_what_was_not_read() {
    let dir = scratch("snapshot");
    let named = config("psa-aee2010", Some("BSI2010"));
    let read = |misbehave: &[(&str, &str)], module: &str, name: &str| -> serde_json::Value {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).unwrap();
        let file = backup::save(&named, car(misbehave), module, &dir)
            .unwrap()
            .file;
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    };
    let body = read(&[], "bsi", "bsi");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["identification"][0]["id"], "F080");
    assert!(
        body["identification"][0]["raw"]
            .as_str()
            .unwrap()
            .starts_with("98 09 15 48 80")
    );
    let zones = body["zones"].as_array().unwrap();
    let locked = zones.iter().find(|z| z["zone"] == "B003").unwrap();
    assert!(locked["error"].as_str().unwrap().contains("refused"));

    let multimedia = read(&[], "ivi", "ivi");
    assert!(
        multimedia["identification"][0]["raw"]
            .as_str()
            .unwrap()
            .ends_with("04 34")
    );

    // Not readable: the reason is kept in its place.
    let unread = read(&[("22F080", "652 03 7F 22 31")], "bsi", "unread");
    assert!(unread["identification"][0]["raw"].is_null());
    assert!(unread["identification"][0]["error"].is_string());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unconfirmed_session_is_reported_when_nothing_is_decoded() {
    // F080 is read only in the extended session and shows no known kind.
    let mut car = Box::new(Simulator::new());
    car.answer("22F080", &f080("00 99", "99 99 99 99"));
    car.answer_first("22F080", "664 03 7F 22 31");
    car.answer("1001", "NO DATA");
    let error = zones(&psa(), car, None).err().unwrap();
    assert!(error.contains("not identified"), "{error}");
    assert!(error.contains("default session"), "{error}");
}
