use super::common::*;
use argamak::store::{CopyFault, Side, Store, StoreError};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn mode(path: &std::path::Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn set_mode(path: &std::path::Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn saved_snapshot_is_in_both_directories_private_and_loads_back() {
    let d = dirs();
    let mut store = d.open();
    let snap = snapshot(SERIAL, 10, true);
    assert!(store.save("before", &snap).unwrap());

    for dir in [&d.a, &d.b] {
        assert_eq!(mode(&file(dir, "before")), 0o600);
        assert_eq!(mode(dir), 0o700);
    }
    assert_eq!(
        fs::read(file(&d.a, "before")).unwrap(),
        fs::read(file(&d.b, "before")).unwrap()
    );
    let loaded = store.load("before", true).unwrap();
    assert!(loaded.snapshot == snap);
    assert!(loaded.original);
    assert!(loaded.fault.is_none());
}

#[test]
fn one_place_is_refused() {
    let d = dirs();
    fs::create_dir_all(&d.a).unwrap();
    let link = d.root.join("link");
    std::os::unix::fs::symlink(&d.a, &link).unwrap();
    let dotted = d.a.join("..").join("primary copy");
    let mut same = vec![d.a.clone(), link, dotted];
    let upper = d.root.join("PRIMARY COPY");
    if upper.exists() {
        same.push(upper);
    }
    for other in same {
        assert!(
            matches!(Store::open(&d.a, &other), Err(StoreError::SameDirectory)),
            "{other:?}"
        );
    }
}

#[test]
fn a_snapshot_is_never_overwritten() {
    let d = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 10, true)).unwrap();
    let before = fs::read(file(&d.a, "one")).unwrap();
    let again = store.save("one", &snapshot(SERIAL, 11, true));
    assert!(matches!(again, Err(StoreError::Exists(_))));
    assert_eq!(fs::read(file(&d.a, "one")).unwrap(), before);

    // The name is taken even if only one directory holds it.
    fs::remove_file(file(&d.a, "one")).unwrap();
    let again = store.save("one", &snapshot(SERIAL, 11, true));
    assert!(matches!(again, Err(StoreError::Exists(_))));
}

#[test]
fn names_that_leave_the_directory_are_refused_and_not_echoed() {
    let d = dirs();
    let mut store = d.open();
    let long = "x".repeat(101);
    for name in ["", "../out", "a/b", ".hidden", "a b", "\u{e7}", &long] {
        let saved = store.save(name, &snapshot(SERIAL, 10, true));
        assert!(matches!(saved, Err(StoreError::BadName)), "{name:?}");
        assert!(matches!(store.load(name, true), Err(StoreError::BadName)));
    }
}

#[test]
fn one_damaged_copy_is_reported_and_the_other_used() {
    for (side, path_of) in [(Side::Primary, 0), (Side::Secondary, 1)] {
        for damage in ["flip", "cut", "empty", "gone", "locked"] {
            let d = dirs();
            let mut store = d.open();
            let snap = snapshot(SERIAL, 10, true);
            store.save("one", &snap).unwrap();
            let path = file([&d.a, &d.b][path_of], "one");
            let expected = match damage {
                "flip" => {
                    flip_last_digit(&path);
                    CopyFault::Damaged
                }
                "cut" => {
                    cut(&path, 7);
                    CopyFault::Damaged
                }
                "empty" => {
                    fs::write(&path, b"").unwrap();
                    CopyFault::Damaged
                }
                "gone" => {
                    fs::remove_file(&path).unwrap();
                    CopyFault::Missing
                }
                _ => {
                    set_mode(&path, 0o000);
                    CopyFault::Unreadable(std::io::ErrorKind::PermissionDenied)
                }
            };
            let loaded = store.load("one", true).unwrap();
            assert!(loaded.snapshot == snap, "{damage}");
            assert_eq!(loaded.fault, Some((side, expected)), "{damage}");
        }
    }
}

#[test]
fn two_bad_copies_and_an_unknown_name_are_errors() {
    let d = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 10, true)).unwrap();
    cut(&file(&d.a, "one"), 3);
    flip_last_digit(&file(&d.b, "one"));
    assert!(matches!(
        store.load("one", true),
        Err(StoreError::NoGoodCopy { .. })
    ));
    assert!(matches!(
        store.load("two", true),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn two_intact_copies_that_differ_are_an_error() {
    let d = dirs();
    let other = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 10, true)).unwrap();
    other
        .open()
        .save("one", &snapshot(SERIAL, 99, true))
        .unwrap();
    fs::copy(file(&other.a, "one"), file(&d.b, "one")).unwrap();
    assert!(matches!(
        store.load("one", true),
        Err(StoreError::CopiesDiffer(_))
    ));
    assert!(matches!(
        store.original(&unit(SERIAL), true),
        Err(StoreError::CopiesDiffer(_))
    ));
}

#[test]
fn the_first_snapshot_of_a_unit_is_the_original() {
    let d = dirs();
    let mut store = d.open();
    assert!(store.original(&unit(SERIAL), true).unwrap().is_none());
    assert!(store.save("z-first", &snapshot(SERIAL, 500, true)).unwrap());
    // A later save with an earlier clock and an earlier name does not take its place.
    assert!(
        !store
            .save("a-second", &snapshot(SERIAL, 100, true))
            .unwrap()
    );
    assert!(store.save("other", &snapshot("OTHER", 600, true)).unwrap());
    drop(store);

    let store = d.open();
    let (name, loaded) = store.original(&unit(SERIAL), true).unwrap().unwrap();
    assert_eq!(name, "z-first");
    assert_eq!(loaded.snapshot.taken_at, 500);
}

#[test]
fn simulator_and_vehicle_snapshots_never_mix() {
    let d = dirs();
    let mut store = d.open();
    assert!(store.save("sim", &snapshot(SERIAL, 10, true)).unwrap());
    assert!(store.original(&unit(SERIAL), false).unwrap().is_none());
    assert!(store.save("car", &snapshot(SERIAL, 20, false)).unwrap());
    assert_eq!(
        store.original(&unit(SERIAL), false).unwrap().unwrap().0,
        "car"
    );
    assert_eq!(
        store.original(&unit(SERIAL), true).unwrap().unwrap().0,
        "sim"
    );
    assert!(matches!(
        store.load("sim", false),
        Err(StoreError::WrongSource(_))
    ));
    assert!(matches!(
        store.load("car", true),
        Err(StoreError::WrongSource(_))
    ));
}

#[test]
fn a_lost_original_is_not_replaced_by_a_later_snapshot() {
    let d = dirs();
    let mut store = d.open();
    store.save("first", &snapshot(SERIAL, 10, true)).unwrap();
    cut(&file(&d.a, "first"), 3);
    cut(&file(&d.b, "first"), 3);
    assert!(matches!(
        store.original(&unit(SERIAL), true),
        Err(StoreError::OriginalUnknown)
    ));
    // The damaged file may have been this unit's, so nothing is stored under either answer.
    assert!(matches!(
        store.save("second", &snapshot(SERIAL, 20, true)),
        Err(StoreError::OriginalUnknown)
    ));
    assert!(!file(&d.a, "second").exists() && !file(&d.b, "second").exists());
    assert!(matches!(
        store.original(&unit(SERIAL), true),
        Err(StoreError::OriginalUnknown)
    ));
}

#[test]
fn a_read_only_directory_stops_a_save() {
    let d = dirs();
    let mut store = d.open();
    set_mode(&d.b, 0o500);
    let saved = store.save("one", &snapshot(SERIAL, 10, true));
    set_mode(&d.b, 0o700);
    assert!(matches!(saved, Err(StoreError::Io { .. })));
}

#[test]
fn a_disappearing_secondary_stops_saves_and_is_reported_on_load() {
    let d = dirs();
    let mut store = d.open();
    let snap = snapshot(SERIAL, 10, true);
    store.save("one", &snap).unwrap();
    fs::rename(&d.b, d.root.join("unplugged")).unwrap();

    let saved = store.save("two", &snapshot(SERIAL, 20, true));
    assert!(matches!(saved, Err(StoreError::Io { .. })));
    assert!(!d.b.exists(), "the directory must not be made again");
    let loaded = store.load("one", true).unwrap();
    assert_eq!(loaded.fault, Some((Side::Secondary, CopyFault::Missing)));
    assert_eq!(
        store.original(&unit(SERIAL), true).unwrap().unwrap().0,
        "one"
    );

    fs::rename(&d.a, d.root.join("gone too")).unwrap();
    assert!(matches!(
        store.original(&unit(SERIAL), true),
        Err(StoreError::Io { .. })
    ));
}

#[test]
fn what_a_killed_save_left_behind_is_neither_used_nor_removed() {
    let d = dirs();
    let mut store = d.open();
    let left = d.a.join(".one.snapshot.0.tmp");
    fs::write(&left, b"half").unwrap();
    // Metadata files some file systems add next to real ones.
    fs::write(d.a.join("._one.snapshot"), b"junk").unwrap();
    assert!(store.save("one", &snapshot(SERIAL, 10, true)).unwrap());
    assert_eq!(fs::read(&left).unwrap(), b"half");
    assert_eq!(
        store.original(&unit(SERIAL), true).unwrap().unwrap().0,
        "one"
    );
}

#[test]
fn identity_is_not_in_file_names_or_errors() {
    let d = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 10, true)).unwrap();
    let mut errors = vec![
        store.save("one", &snapshot(SERIAL, 10, true)).unwrap_err(),
        store.load("one", false).err().unwrap(),
    ];
    // Valid JSON of the wrong shape, so that a parser message would quote the value.
    for dir in [&d.a, &d.b] {
        let path = file(dir, "one");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            text.replace("\"taken_at\":10", &format!("\"taken_at\":\"{SERIAL}\"")),
        )
        .unwrap();
    }
    errors.push(store.load("one", true).err().unwrap());
    for error in errors {
        let text = format!("{error} {error:?}");
        assert!(!text.contains(SERIAL), "{text}");
    }
    for dir in [&d.a, &d.b] {
        for entry in fs::read_dir(dir).unwrap() {
            assert!(
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(SERIAL)
            );
        }
    }
}

#[test]
fn a_snapshot_taken_after_a_change_is_not_the_original() {
    let d = dirs();
    let mut store = d.open();
    store.save("first", &snapshot(SERIAL, 10, true)).unwrap();
    let id = store.begin(&plan(11)).unwrap();
    store
        .mark(id, argamak::store::ChangeState::Verified)
        .unwrap();
    for dir in [&d.a, &d.b] {
        fs::remove_file(file(dir, "first")).unwrap();
    }

    let changed_before = |store: &Store| {
        let error = store.original(&unit(SERIAL), true).err().unwrap();
        assert!(matches!(error, StoreError::ChangedBefore), "{error}");
        assert!(
            error.to_string().contains("before its first change"),
            "{error}"
        );
    };
    changed_before(&store);
    assert!(!store.save("later", &snapshot(SERIAL, 20, true)).unwrap());
    changed_before(&store);
    assert!(!store.load("later", true).unwrap().original);

    // Another unit, and the same one as a vehicle, have no change in the journal.
    assert!(store.save("other", &snapshot("OTHER", 30, true)).unwrap());
    assert!(store.save("car", &snapshot(SERIAL, 40, false)).unwrap());
}

#[test]
fn a_snapshot_is_lost_only_when_no_copy_can_come_back() {
    let d = dirs();
    let mut store = d.open();
    let (a, b) = (file(&d.a, "one"), file(&d.b, "one"));
    store.save("one", &snapshot(SERIAL, 10, true)).unwrap();
    assert!(!store.is_lost("one").unwrap());
    cut(&a, 3);
    assert!(!store.is_lost("one").unwrap(), "one copy is good");
    set_mode(&a, 0o000);
    assert!(!store.is_lost("one").unwrap(), "one copy is good");
    set_mode(&a, 0o600);

    set_mode(&b, 0o000);
    assert!(matches!(store.is_lost("one"), Err(StoreError::Io { .. })));
    set_mode(&b, 0o600);
    fs::rename(&d.b, d.root.join("unplugged")).unwrap();
    assert!(matches!(store.is_lost("one"), Err(StoreError::Io { .. })));
    fs::rename(d.root.join("unplugged"), &d.b).unwrap();

    fs::remove_file(&b).unwrap();
    assert!(store.is_lost("one").unwrap());
    assert!(store.is_lost("no name").is_err());
    fs::remove_file(&a).unwrap();
    assert!(store.is_lost("one").unwrap());
}

#[test]
fn a_plan_never_replaces_another_and_is_private() {
    let d = dirs();
    let mut store = d.open();
    let first = store.save_plan("bsi-1-2327", &plan(1)).unwrap();
    let second = store.save_plan("bsi-1-2327", &plan(2)).unwrap();
    assert_eq!(
        (first.as_str(), second.as_str()),
        ("bsi-1-2327", "bsi-1-2327-2")
    );
    assert!(store.load_plan(&first).unwrap() == plan(1));
    assert!(store.load_plan(&second).unwrap() == plan(2));
    let file = d.a.join("plans/bsi-1-2327.plan");
    assert_eq!(mode(&file), 0o600);
    fs::write(&file, "{").unwrap();
    assert!(matches!(
        store.load_plan(&first),
        Err(StoreError::DamagedPlan(_))
    ));
    assert!(matches!(
        store.load_plan("none"),
        Err(StoreError::NoPlan(_))
    ));
    assert!(matches!(
        store.load_plan("../journal"),
        Err(StoreError::BadName)
    ));
}
