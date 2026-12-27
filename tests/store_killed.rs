//! Writes that the system cuts off, and kills at any moment. The tests here start processes, and a
//! process that starts holds the locks of this one for a moment. So they are a program of their own
//! and run one at a time.
#[path = "store/common.rs"]
mod common;

use argamak::store::ChangeState::{Intended, NotChanged, Verified};
use argamak::store::{Entry, Store, StoreError};
use common::*;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const ROOT: &str = "STORE_ATTACK_ROOT";
const JOB: &str = "STORE_ATTACK_JOB";

fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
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
        .args(["--exact", "child", "--test-threads=1"])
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
    let _alone = alone();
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
    let _alone = alone();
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
    let _alone = alone();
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
