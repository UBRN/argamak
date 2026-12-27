//! Two store directories and what goes into them.

#![allow(dead_code)]
use argamak::store::ChangeState;
use argamak::store::{Entry, FaultRead, Plan, Snapshot, Store, UnitId, ZoneRead};
use std::path::{Path, PathBuf};

pub const SERIAL: &str = "SERIAL-0042-IDENTITY";

pub struct Dirs {
    _root: tempfile::TempDir,
    pub root: PathBuf,
    pub a: PathBuf,
    pub b: PathBuf,
}

/// Two store directories below a path with spaces and non-ASCII letters.
pub fn dirs() -> Dirs {
    let temp = tempfile::tempdir().unwrap();
    let root = temp
        .path()
        .join("Ablage f\u{fc}r \u{e7}\u{15f}\u{131} snapshots");
    let a = root.join("primary copy");
    let b = root.join("second copy");
    Dirs {
        _root: temp,
        root,
        a,
        b,
    }
}

impl Dirs {
    pub fn open(&self) -> Store {
        match Store::open(&self.a, &self.b) {
            Ok(store) => store,
            Err(error) => panic!("open failed: {error}"),
        }
    }
}

pub fn unit(serial: &str) -> UnitId {
    UnitId {
        profile: "test-profile".into(),
        module: "body".into(),
        answers: [(0xF18C, serial.as_bytes().to_vec())].into(),
    }
}

pub fn snapshot(serial: &str, taken_at: u64, simulated: bool) -> Snapshot {
    Snapshot {
        tool_version: "0.0.1".into(),
        taken_at,
        unit: unit(serial),
        simulated,
        zones: [
            (0x2100, ZoneRead::Bytes(vec![1, 2, 3])),
            (0x2101, ZoneRead::NotAvailable { code: 0x31 }),
        ]
        .into(),
        faults: FaultRead::Codes([].into()),
    }
}

pub fn plan(created_at: u64) -> Plan {
    Plan {
        unit: unit(SERIAL),
        simulated: true,
        zone: 0x2100,
        field: "welcome light".into(),
        old_choice: "off".into(),
        new_choice: "on".into(),
        old: vec![1, 2, 3],
        new: vec![1, 2, 7],
        snapshot: "before".into(),
        created_at,
        expires_at: created_at + 600,
    }
}

pub fn file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.snapshot"))
}

pub fn journal(dir: &Path) -> PathBuf {
    dir.join("journal.log")
}

pub fn cut(path: &Path, bytes: usize) {
    let data = std::fs::read(path).unwrap();
    std::fs::write(path, &data[..data.len() - bytes]).unwrap();
}

pub fn flip_last_digit(path: &Path) {
    let mut data = std::fs::read(path).unwrap();
    let at = data.iter().rposition(u8::is_ascii_digit).unwrap();
    data[at] = if data[at] == b'9' { b'8' } else { data[at] + 1 };
    std::fs::write(path, data).unwrap();
}

/// The state of each open entry; `None` for a damaged line.
pub fn states(store: &Store) -> Vec<Option<ChangeState>> {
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

/// Larger than any file size limit used here.
pub fn large_snapshot(taken_at: u64) -> Snapshot {
    let mut large = snapshot(SERIAL, taken_at, true);
    large
        .zones
        .insert(0x2200, ZoneRead::Bytes(vec![0xA5; 200_000]));
    large
}
