use super::common::*;
use argamak::store::ChangeState::{self, ClosedUnknown, Intended, NotChanged, Unknown, Verified};
use argamak::store::{Attempt, Entry, EntryId, Store, StoreError};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn open(store: &Store) -> Vec<(EntryId, Option<ChangeState>)> {
    store
        .open_entries()
        .unwrap()
        .into_iter()
        .map(|entry| match entry {
            Entry::Change { id, state, .. } => (id, Some(state)),
            Entry::Damaged { id } => (id, None),
        })
        .collect()
}

fn states(store: &Store) -> Vec<Option<ChangeState>> {
    open(store).into_iter().map(|(_, state)| state).collect()
}

#[test]
fn an_entry_is_open_from_begin_until_it_is_settled() {
    let d = dirs();
    let mut store = d.open();
    assert!(states(&store).is_empty());
    let id = store.begin(&plan(1)).unwrap();
    assert_eq!(states(&store), [Some(Intended)]);
    assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));
    assert!(matches!(
        store.mark(id, Intended),
        Err(StoreError::BadState)
    ));

    store.mark(id, Unknown).unwrap();
    assert_eq!(states(&store), [Some(Unknown)]);
    assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));

    store.mark(id, Verified).unwrap();
    assert!(states(&store).is_empty());
    assert!(matches!(
        store.mark(id, NotChanged),
        Err(StoreError::NotOpen)
    ));
    let next = store.begin(&plan(1)).unwrap();
    assert!(next != id);
    assert_eq!(
        states(&store),
        [Some(Intended)],
        "a repeated plan is a new entry"
    );
}

#[test]
fn the_journal_keeps_the_plan_and_its_history_across_starts() {
    let d = dirs();
    let mut store = d.open();
    let first = store.begin(&plan(1)).unwrap();
    store.mark(first, Verified).unwrap();
    let vehicle = argamak::store::Plan {
        simulated: false,
        ..plan(2)
    };
    store.begin(&vehicle).unwrap();
    drop(store);

    let store = d.open();
    let entries = store.entries().unwrap();
    assert_eq!(entries.len(), 2);
    for (entry, (want_state, want_plan)) in entries
        .iter()
        .zip([(Verified, plan(1)), (Intended, vehicle)])
    {
        let Entry::Change { state, plan, .. } = entry else {
            panic!("damaged");
        };
        assert_eq!(*state, want_state);
        assert!(**plan == want_plan);
    }
    for dir in [&d.a, &d.b] {
        assert_eq!(
            fs::metadata(journal(dir)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn an_open_entry_survives_the_loss_of_one_directory_and_a_swap() {
    let d = dirs();
    let mut store = d.open();
    store.begin(&plan(1)).unwrap();
    drop(store);

    let swapped = Store::open(&d.b, &d.a).ok().unwrap();
    assert_eq!(states(&swapped), [Some(Intended)]);
    drop(swapped);

    fs::remove_dir_all(&d.a).unwrap();
    let mut store = d.open();
    assert_eq!(states(&store), [Some(Intended)]);
    assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));
}

#[test]
fn a_torn_line_in_one_copy_counts_as_open() {
    let d = dirs();
    let mut store = d.open();
    store.begin(&plan(1)).unwrap();
    cut(&journal(&d.a), 20);
    assert_eq!(states(&store), [Some(Intended), None]);
}

#[test]
fn a_torn_begin_blocks_until_it_is_dismissed() {
    for cut_bytes in [1, 20] {
        let d = dirs();
        let mut store = d.open();
        store.begin(&plan(1)).unwrap();
        cut(&journal(&d.a), cut_bytes);
        cut(&journal(&d.b), cut_bytes);
        let found = open(&store);
        assert_eq!(found.len(), 1);
        assert!(found[0].1.is_none());
        assert!(matches!(store.begin(&plan(2)), Err(StoreError::ChangeOpen)));
        assert!(matches!(
            store.mark(found[0].0, Unknown),
            Err(StoreError::BadState)
        ));

        store.mark(found[0].0, NotChanged).unwrap();
        assert!(states(&store).is_empty(), "cut {cut_bytes}");
        let id = store.begin(&plan(2)).unwrap();
        store.mark(id, Verified).unwrap();
        drop(store);
        assert!(states(&d.open()).is_empty());
    }
}

#[test]
fn a_torn_mark_never_settles_the_entry() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    store.mark(id, Verified).unwrap();
    cut(&journal(&d.a), 1);
    cut(&journal(&d.b), 1);
    let found = open(&store);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].1, Some(Intended));

    // Writing after a torn line must not complete it.
    store.mark(found[1].0, Verified).unwrap();
    assert_eq!(states(&store), [Some(Intended)]);
    store.mark(id, NotChanged).unwrap();
    assert!(states(&store).is_empty());
}

#[test]
fn a_damaged_line_counts_as_open() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    store.mark(id, Verified).unwrap();
    flip_last_digit(&journal(&d.b));
    let found = open(&store);
    assert_eq!(found.len(), 1);
    assert!(found[0].1.is_none());
}

#[test]
fn begin_needs_both_copies() {
    let d = dirs();
    let mut store = d.open();
    fs::set_permissions(journal(&d.b), fs::Permissions::from_mode(0o400)).unwrap();
    assert!(matches!(store.begin(&plan(1)), Err(StoreError::Io { .. })));
    // The first copy has the record, so it has to be settled.
    assert_eq!(states(&store), [Some(Intended)]);

    let d = dirs();
    let mut store = d.open();
    fs::rename(&d.b, d.root.join("unplugged")).unwrap();
    assert!(matches!(store.begin(&plan(1)), Err(StoreError::Io { .. })));
    assert!(!d.b.exists());

    // A journal removed while the store is open is not silently started again.
    let d = dirs();
    let mut store = d.open();
    fs::remove_file(journal(&d.a)).unwrap();
    assert!(matches!(store.begin(&plan(1)), Err(StoreError::Io { .. })));
}

#[test]
fn copies_that_tell_different_stories_are_an_error() {
    let d = dirs();
    let other = dirs();
    d.open().begin(&plan(1)).unwrap();
    other.open().begin(&plan(2)).unwrap();
    fs::copy(journal(&other.a), journal(&d.b)).unwrap();
    assert!(matches!(
        d.open().open_entries(),
        Err(StoreError::JournalConflict(1))
    ));
}

#[test]
fn the_log_has_one_line_per_attempt_and_no_identity() {
    let d = dirs();
    let mut store = d.open();
    let attempt = |outcome| Attempt {
        at: 7,
        action: "apply",
        simulated: true,
        module: "body",
        zone: 0x2100,
        field: "welcome\nlight",
        old_choice: "off",
        new_choice: "on",
        outcome,
    };
    let path = d.a.join("attempts.jsonl");
    store.log(&attempt("verified")).unwrap();
    store.log(&attempt("refused: low voltage")).unwrap();
    cut(&path, 5);
    store.log(&attempt("not changed")).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(text.ends_with('\n'));
    for (line, outcome) in [(lines[0], "verified"), (lines[2], "not changed")] {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["outcome"], outcome);
        assert_eq!(value["field"], "welcome\nlight");
        assert_eq!(value["at"], 7);
    }
    assert!(!text.contains(SERIAL));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn a_new_change_never_takes_the_number_of_a_settled_one() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    store.mark(id, Verified).unwrap();
    for dir in [&d.a, &d.b] {
        let text = fs::read_to_string(journal(dir)).unwrap();
        fs::write(journal(dir), text.replace("Begin", "Bexin")).unwrap();
    }
    for (damaged, _) in open(&store) {
        store.mark(damaged, NotChanged).unwrap();
    }
    store.begin(&plan(2)).unwrap();
    assert_eq!(states(&store), [Some(Intended)]);
}

#[test]
fn a_dismissal_in_one_copy_settles_a_damaged_line_in_the_other() {
    let d = dirs();
    let mut store = d.open();
    store.begin(&plan(1)).unwrap();
    cut(&journal(&d.b), 20);
    let damaged = open(&store)[1].0;
    fs::set_permissions(journal(&d.b), fs::Permissions::from_mode(0o400)).unwrap();
    // The first copy takes the dismissal, the second cannot.
    let marked = store.mark(damaged, Verified);
    assert!(matches!(marked, Err(StoreError::Io { .. })));
    assert_eq!(states(&store), [Some(Intended)]);
}

#[test]
fn a_change_closed_as_unknown_no_longer_blocks_and_stays_on_record() {
    let d = dirs();
    let mut store = d.open();
    let id = store.begin(&plan(1)).unwrap();
    store.mark(id, Unknown).unwrap();
    store.mark(id, ClosedUnknown).unwrap();
    assert!(matches!(store.mark(id, Verified), Err(StoreError::NotOpen)));
    drop(store);
    let mut store = d.open();
    assert!(states(&store).is_empty());
    let entries = store.entries().unwrap();
    assert!(matches!(
        entries[..],
        [Entry::Change {
            state: ClosedUnknown,
            ..
        }]
    ));
    store.begin(&plan(2)).unwrap();
}
