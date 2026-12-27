//! Hostile use of the store: writes cut off by the system, kills at any moment, replaced
//! directories, removed locks and files the store did not write. Every test states what must hold.
use super::common::*;
use argamak::store::ChangeState::{self, Intended, NotChanged, Unknown, Verified};
use argamak::store::{Entry, Store, StoreError};
use argamak::store::{Snapshot, ZoneRead};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

const ROOT: &str = "STORE_ATTACK_ROOT";
const JOB: &str = "STORE_ATTACK_JOB";

fn states(store: &Store) -> Vec<Option<ChangeState>> {
    store
        .open_entries()
        .unwrap()
        .into_iter()
        .map(|entry| match entry {
            Entry::Change { state, .. } => Some(state),
            Entry::Damaged { .. } => None,
        })
        .collect()
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Larger than any file size limit used here.
fn large_snapshot(taken_at: u64) -> Snapshot {
    let mut large = snapshot(SERIAL, taken_at, true);
    large
        .zones
        .insert(0x2200, ZoneRead::Bytes(vec![0xA5; 200_000]));
    large
}

fn note(root: &Path, text: &str) {
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(root.join("acks"))
        .unwrap();
    file.write_all(format!("{text}\n").as_bytes()).unwrap();
}

/// Does nothing unless started as a child by one of the tests below.
#[test]
fn child() {
    let Some(root) = std::env::var_os(ROOT) else {
        return;
    };
    let root = PathBuf::from(root);
    let mut store = Store::open(&root.join("primary copy"), &root.join("second copy"))
        .ok()
        .unwrap();
    match std::env::var(JOB).unwrap().as_str() {
        "large begin" => {
            let mut large = plan(2);
            large.old = vec![1; 200_000];
            let begun = store.begin(&large);
            assert!(matches!(begun, Err(StoreError::Io { .. })));
            note(&root, "refused");
        }
        "large save" => {
            let saved = store.save("large", &large_snapshot(5));
            assert!(matches!(saved, Err(StoreError::Io { .. })));
            note(&root, "refused");
        }
        "cycle" => {
            for number in 0..=u64::MAX {
                let name = format!("s{}-{number}", std::process::id());
                store.save(&name, &snapshot(SERIAL, number, true)).unwrap();
                note(&root, &format!("saved {name}"));
                let id = store.begin(&plan(number)).unwrap();
                note(&root, "begun");
                note(&root, "marking");
                store.mark(id, Verified).unwrap();
                note(&root, "marked");
            }
        }
        other => panic!("no job {other}"),
    }
}

fn child_command(program: &mut Command, root: &Path, job: &str) {
    program
        .args(["--exact", "attack::child", "--test-threads=1"])
        .env(ROOT, root)
        .env(JOB, job);
}

/// Runs a job under a small file size limit, so that the system cuts a write off in the middle.
/// With `killed` the process dies at that point, otherwise the write returns an error.
fn limited(root: &Path, job: &str, killed: bool) -> ExitStatus {
    let trap = if killed { "" } else { "trap '' XFSZ; " };
    let script = format!("ulimit -c 0; ulimit -f 8; {trap}exec \"$0\" \"$@\"");
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", &script])
        .arg(std::env::current_exe().unwrap());
    child_command(&mut shell, root, job);
    shell.output().unwrap().status
}

#[test]
fn a_begin_cut_off_by_the_system_is_open_and_blocks() {
    for killed in [false, true] {
        let d = dirs();
        let mut store = d.open();
        let id = store.begin(&plan(1)).unwrap();
        store.mark(id, Verified).unwrap();
        drop(store);

        let status = limited(&d.root, "large begin", killed);
        assert_eq!(status.success(), !killed, "{status}");

        let mut store = d.open();
        assert_eq!(states(&store), [None], "killed: {killed}");
        assert!(matches!(store.begin(&plan(3)), Err(StoreError::ChangeOpen)));
        let id = match store.open_entries().unwrap().remove(0) {
            Entry::Damaged { id } | Entry::Change { id, .. } => id,
        };
        store.mark(id, NotChanged).unwrap();
        store.begin(&plan(3)).unwrap();
        assert_eq!(states(&store), [Some(Intended)]);
        assert_eq!(store.entries().unwrap().len(), 2);
    }
}

#[test]
fn a_save_cut_off_by_the_system_is_not_a_snapshot() {
    for killed in [false, true] {
        let d = dirs();
        drop(d.open());
        let status = limited(&d.root, "large save", killed);
        assert_eq!(status.success(), !killed, "{status}");

        let mut store = d.open();
        assert!(matches!(
            store.load("large", true),
            Err(StoreError::NotFound(_))
        ));
        assert!(store.save("large", &large_snapshot(6)).unwrap());
        let loaded = store.load("large", true).unwrap();
        assert!(loaded.fault.is_none());
        assert!(loaded.snapshot == large_snapshot(6));
    }
}

#[test]
fn a_kill_at_any_moment_loses_nothing_that_was_confirmed() {
    let d = dirs();
    drop(d.open());
    let mut first_saved: Option<String> = None;
    for round in 0..25u64 {
        let _ = fs::remove_file(d.root.join("acks"));
        let mut program = Command::new(std::env::current_exe().unwrap());
        child_command(&mut program, &d.root, "cycle");
        let mut child = program.stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(60 + round * 17));
        child.kill().unwrap();
        child.wait().unwrap();

        let acks = fs::read_to_string(d.root.join("acks")).unwrap_or_default();
        let mut store = d.open();
        for name in acks.lines().filter_map(|line| line.strip_prefix("saved ")) {
            assert!(store.load(name, true).unwrap().fault.is_none());
            first_saved.get_or_insert_with(|| name.to_owned());
        }
        let open = store.open_entries().unwrap();
        match acks.lines().last() {
            Some("begun") => assert!(!open.is_empty(), "round {round}"),
            Some("marked") => assert!(open.is_empty(), "round {round}"),
            _ => {}
        }
        for entry in open {
            let (Entry::Change { id, .. } | Entry::Damaged { id }) = entry;
            store.mark(id, NotChanged).unwrap();
        }
        assert!(states(&store).is_empty());
        if first_saved.is_some() {
            assert!(store.original(&unit(SERIAL), true).unwrap().is_some());
        }
    }
    assert!(first_saved.is_some(), "no child got as far as a save");
}

#[test]
fn removing_the_lock_file_does_not_let_a_second_user_in() {
    let d = dirs();
    let _first = d.open();
    for dir in [&d.a, &d.b] {
        let _ = fs::remove_file(dir.join("lock"));
    }
    assert!(matches!(Store::open(&d.a, &d.b), Err(StoreError::InUse)));
}

#[test]
fn a_file_that_appears_during_a_save_is_not_overwritten() {
    let d = dirs();
    let mut store = d.open();
    let (first, second) = (file(&d.a, "one"), file(&d.b, "one"));
    let writer = std::thread::spawn(move || {
        while !first.exists() {
            std::hint::spin_loop();
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&second)
            .and_then(|mut file| file.write_all(b"written by something else"))
            .is_ok()
    });
    let saved = store.save("one", &large_snapshot(1));
    assert!(writer.join().unwrap(), "the other file came too late");
    assert_eq!(
        fs::read(file(&d.b, "one")).unwrap()[..7],
        b"written"[..],
        "a file the store did not write was replaced"
    );
    assert!(saved.is_err());
}

#[test]
fn an_unreadable_simulator_snapshot_does_not_cost_a_vehicle_its_original() {
    let d = dirs();
    let mut store = d.open();
    store.save("sim", &snapshot("SIM", 1, true)).unwrap();
    for dir in [&d.a, &d.b] {
        cut(&file(dir, "sim"), 3);
    }
    // To refuse the save is fine. To accept it and never know the original again is not.
    if store.save("car", &snapshot(SERIAL, 2, false)).is_ok() {
        for (dir, number) in [(&d.a, 1), (&d.b, 2)] {
            fs::rename(file(dir, "sim"), d.root.join(format!("aside {number}"))).unwrap();
        }
        let original = store.original(&unit(SERIAL), false);
        assert!(
            matches!(&original, Ok(Some((name, _))) if name == "car"),
            "{:?}",
            original.err()
        );
    }
}

#[test]
fn a_repeated_first_save_leaves_the_original_in_both_directories() {
    let d = dirs();
    let mut store = d.open();
    set_mode(&d.b, 0o500);
    assert!(store.save("try-1", &snapshot(SERIAL, 1, true)).is_err());
    set_mode(&d.b, 0o700);
    store.save("try-2", &snapshot(SERIAL, 2, true)).unwrap();
    let (name, original) = store.original(&unit(SERIAL), true).unwrap().unwrap();
    assert_eq!(original.fault, None, "original is {name}");
}

#[test]
fn a_replaced_directory_protects_the_open_entry_again() {
    let d = dirs();
    let mut store = d.open();
    store.begin(&plan(1)).unwrap();
    drop(store);
    // The second directory is lost and replaced, and the store is used with the new one.
    fs::remove_dir_all(&d.b).unwrap();
    let store = d.open();
    assert_eq!(states(&store), [Some(Intended)]);
    drop(store);
    // Later the first one is lost too. There were two directories all along.
    fs::remove_dir_all(&d.a).unwrap();
    assert_eq!(states(&d.open()), [Some(Intended)]);
}

#[test]
fn a_mark_that_failed_halfway_can_be_repeated() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    set_mode(&journal(&d.b), 0o400);
    assert!(store.mark(id, Verified).is_err());
    set_mode(&journal(&d.b), 0o600);
    let repeated = store.mark(id, Verified);
    assert!(repeated.is_ok(), "{:?}", repeated.err());
    assert_eq!(
        fs::read(journal(&d.a)).unwrap(),
        fs::read(journal(&d.b)).unwrap()
    );
}

#[test]
fn copies_that_settle_a_change_differently_are_an_error() {
    let d = dirs();
    let id = d.open().begin(&plan(1)).unwrap();
    // Each directory is used for a while with a different partner.
    let (c, e) = (d.root.join("third"), d.root.join("fourth"));
    let mut left = Store::open(&d.a, &c).ok().unwrap();
    left.mark(id, Verified).unwrap();
    let mut right = Store::open(&d.b, &e).ok().unwrap();
    right.mark(id, NotChanged).unwrap();
    drop((left, right));

    let story = |first: &Path, second: &Path| {
        let store = Store::open(first, second).ok().unwrap();
        match store.entries() {
            Err(_) => None,
            Ok(entries) => match entries[0] {
                Entry::Change { state, .. } => Some(state),
                Entry::Damaged { .. } => None,
            },
        }
    };
    let (one, other) = (story(&d.a, &d.b), story(&d.b, &d.a));
    assert_eq!(one, other, "the order of the directories decides the story");
    assert!(!matches!(one, Some(Verified | NotChanged)));
}

#[test]
fn a_renamed_original_is_not_silently_succeeded() {
    let d = dirs();
    let mut store = d.open();
    store.save("first", &snapshot(SERIAL, 1, true)).unwrap();
    for dir in [&d.a, &d.b] {
        fs::rename(file(dir, "first"), file(dir, "first (1)")).unwrap();
    }
    let second = store.save("second", &snapshot(SERIAL, 2, true));
    assert!(!matches!(second, Ok(true)));
}

#[test]
fn the_highest_number_in_a_journal_is_an_error_and_not_a_crash() {
    let d = dirs();
    let mut store = d.open();
    let json = format!(
        "{{\"Mark\":{{\"seq\":{},\"state\":\"Verified\"}}}}",
        u64::MAX
    );
    let line = format!("{:x} {json}\n", Sha256::digest(&json));
    fs::write(journal(&d.a), line).unwrap();
    assert!(states(&store).is_empty(), "the line has to be a valid one");
    assert!(store.begin(&plan(1)).is_err());
}

#[test]
fn stray_bytes_in_a_journal_block() {
    for junk in [&b"\n"[..], b"\0\0\0\0", b"\0", b"~", b"\xff\xfe\n", b" \n"] {
        for side in 0..2 {
            let d = dirs();
            let mut store = d.open();
            let id = store.begin(&plan(1)).unwrap();
            store.mark(id, Verified).unwrap();
            let path = journal([&d.a, &d.b][side]);
            let bytes = [fs::read(&path).unwrap(), junk.to_vec()].concat();
            fs::write(&path, bytes).unwrap();
            assert_eq!(states(&store), [None], "{junk:?}");
            assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));
        }
    }
}

#[test]
fn every_cut_of_the_journal_is_open_or_a_shorter_true_story() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    let begun = fs::read(journal(&d.a)).unwrap().len();
    store.mark(id, Unknown).unwrap();
    let doubted = fs::read(journal(&d.a)).unwrap().len();
    store.mark(id, Verified).unwrap();
    let whole = fs::read(journal(&d.a)).unwrap();
    for length in 0..=whole.len() {
        for dir in [&d.a, &d.b] {
            fs::write(journal(dir), &whole[..length]).unwrap();
        }
        let expected: &[Option<ChangeState>] = match length {
            0 => &[],
            _ if length == whole.len() => &[],
            _ if length == begun => &[Some(Intended)],
            _ if length == doubted => &[Some(Unknown)],
            _ if length < begun => &[None],
            _ if length < doubted => &[Some(Intended), None],
            _ => &[Some(Unknown), None],
        };
        assert_eq!(states(&store), expected, "length {length}");
    }
}

#[test]
fn every_changed_byte_of_a_snapshot_is_noticed() {
    let d = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 1, true)).unwrap();
    let path = file(&d.a, "one");
    let whole = fs::read(&path).unwrap();
    for at in 0..whole.len() {
        let mut bytes = whole.clone();
        bytes[at] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(
            store.load("one", true).unwrap().fault.is_some(),
            "byte {at}"
        );
    }
    fs::write(&path, [&whole[..], b"\n"].concat()).unwrap();
    assert!(store.load("one", true).unwrap().fault.is_some());
}

#[test]
fn boundary_names_and_sizes_work() {
    let d = dirs();
    let mut store = d.open();
    let longest = "x".repeat(100);
    for name in [longest.as_str(), "a", "a.snapshot", "-", "journal.log"] {
        let mut full = snapshot(SERIAL, u64::MAX, true);
        full.zones = (0..=u16::MAX)
            .step_by(4369)
            .map(|zone| (zone, ZoneRead::Bytes(vec![0xFF; 4095])))
            .collect();
        full.zones.insert(1, ZoneRead::Bytes(Vec::new()));
        store.save(name, &full).unwrap();
        assert!(store.load(name, true).unwrap().snapshot == full);
    }
    assert!(states(&store).is_empty());
}

#[test]
fn a_replaced_directory_gets_the_snapshots_again() {
    let d = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 1, true)).unwrap();
    drop(store);
    fs::remove_dir_all(&d.b).unwrap();
    drop(d.open());
    fs::remove_dir_all(&d.a).unwrap();
    let store = d.open();
    assert_eq!(
        store.original(&unit(SERIAL), true).unwrap().unwrap().0,
        "one"
    );
    assert!(store.load("one", true).unwrap().fault.is_none());
}

#[test]
fn a_torn_line_outlives_the_directory_that_held_it() {
    let d = dirs();
    d.open().begin(&plan(1)).unwrap();
    cut(&journal(&d.a), 20);
    drop(d.open());
    let mended = [&d.a, &d.b].map(|dir| fs::read(journal(dir)).unwrap());
    drop(d.open());
    assert_eq!(
        [&d.a, &d.b].map(|dir| fs::read(journal(dir)).unwrap()),
        mended,
        "a mended journal is not mended again"
    );
    fs::remove_dir_all(&d.a).unwrap();
    assert_eq!(states(&d.open()), [Some(Intended), None]);
}

#[test]
fn a_dismissal_that_failed_halfway_can_be_repeated() {
    let d = dirs();
    let mut store = d.open();
    store.begin(&plan(1)).unwrap();
    cut(&journal(&d.b), 20);
    let damaged = match store.open_entries().unwrap().remove(1) {
        Entry::Damaged { id } => id,
        Entry::Change { .. } => panic!("expected the damaged line"),
    };
    set_mode(&journal(&d.b), 0o400);
    assert!(store.mark(damaged, Verified).is_err());
    set_mode(&journal(&d.b), 0o600);
    store.mark(damaged, Verified).unwrap();
    drop(store);
    fs::remove_dir_all(&d.a).unwrap();
    assert_eq!(states(&d.open()), [Some(Intended)]);
}

#[test]
fn opening_leaves_what_is_there_as_it_is() {
    let d = dirs();
    let other = dirs();
    let mut store = d.open();
    store.save("one", &snapshot(SERIAL, 1, true)).unwrap();
    store.begin(&plan(1)).unwrap();
    drop(store);
    other.open().begin(&plan(2)).unwrap();
    // A damaged snapshot copy, and a journal that contradicts the other one.
    cut(&file(&d.b, "one"), 3);
    fs::copy(journal(&other.a), journal(&d.b)).unwrap();
    let files = || {
        [&d.a, &d.b].map(|dir| [file(dir, "one"), journal(dir)].map(|path| fs::read(path).unwrap()))
    };
    let before = files();
    drop(d.open());
    assert_eq!(files(), before);
}
