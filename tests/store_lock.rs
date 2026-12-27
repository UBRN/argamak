//! Its own test program: a child process is started here, and no other test should run beside it.
#[path = "store/common.rs"]
mod common;

use argamak::store::{Store, StoreError};
use common::*;
use std::process::Command;
use std::time::{Duration, Instant};

const CHILD: &str = "STORE_TEST_CHILD";

/// Runs only as the child of the test below: takes the store, begins a change and waits to be killed.
#[test]
fn child_holds_the_store() {
    let Some(root) = std::env::var_os(CHILD) else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let mut store = Store::open(&root.join("primary copy"), &root.join("second copy"))
        .ok()
        .unwrap();
    store.begin(&plan(1)).unwrap();
    std::fs::write(root.join("ready"), b"").unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn one_process_at_a_time_and_a_killed_one_leaves_its_open_entry() {
    let d = dirs();
    let first = d.open();
    assert!(matches!(Store::open(&d.a, &d.b), Err(StoreError::InUse)));
    // Sharing either directory is enough.
    let spare = d.root.join("spare");
    assert!(matches!(Store::open(&spare, &d.b), Err(StoreError::InUse)));
    assert!(matches!(Store::open(&d.a, &spare), Err(StoreError::InUse)));
    drop(first);

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_holds_the_store", "--test-threads=1"])
        .env(CHILD, &d.root)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !d.root.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(30), "child not ready");
        std::thread::sleep(Duration::from_millis(10));
    }
    let while_alive = Store::open(&d.a, &d.b);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(matches!(while_alive, Err(StoreError::InUse)));

    let mut store = d.open();
    assert_eq!(store.open_entries().unwrap().len(), 1);
    assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));
}
