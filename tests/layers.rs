//! The layers of docs/DESIGN.md point one way: `app` -> `read` and `change` -> `car` -> `link`, with
//! `store` and `knowledge` used from above. This reads the source and fails when a layer names one
//! that it may not use, or when a line for the adapter is made outside the one place for it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Each layer with the layers it may use.
const LAYERS: [(&str, &[&str]); 8] = [
    ("common", &[]),
    ("link", &["common"]),
    ("knowledge", &["common"]),
    ("store", &["common"]),
    ("car", &["common", "link", "knowledge"]),
    ("read", &["common", "link", "knowledge", "store", "car"]),
    ("change", &["common", "link", "knowledge", "store", "car"]),
    (
        "app",
        &[
            "common",
            "link",
            "knowledge",
            "store",
            "car",
            "read",
            "change",
        ],
    ),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    found
}

/// The program text without comments, and without the tests at the end of a file: a test may look
/// at a layer from above.
fn program(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let text = text.split("\nmod tests {").next().unwrap();
    let lines = text.lines().map(|line| line.split("//").next().unwrap());
    lines.collect::<Vec<_>>().join("\n")
}

/// The top level modules that a text names after `crate::`, also in a group.
fn used(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let word = |text: &str| -> String {
        let name = text.trim_start().chars();
        name.take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect()
    };
    for (at, _) in text.match_indices("crate::") {
        let rest = &text[at + "crate::".len()..];
        let Some(group) = rest.trim_start().strip_prefix('{') else {
            found.insert(word(rest));
            continue;
        };
        let (mut depth, mut start) = (0, 0);
        for (i, c) in group.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth > 0 => depth -= 1,
                ',' | '}' if depth == 0 => {
                    found.insert(word(&group[start..i]));
                    start = i + 1;
                    if c == '}' {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    found.remove("");
    found
}

/// Every use of a layer that `allowed` does not name.
fn upward(text: &str, layer: &str, allowed: &[&str]) -> Vec<String> {
    let known: Vec<&str> = LAYERS.iter().map(|(name, _)| *name).collect();
    used(text)
        .into_iter()
        .filter(|name| name != layer && !allowed.contains(&name.as_str()))
        .map(|name| match known.contains(&name.as_str()) {
            true => format!("{layer} uses {name}"),
            false => format!("{layer} uses {name}, which is no layer"),
        })
        .collect()
}

#[test]
fn no_layer_reaches_upward() {
    let mut wrong = Vec::new();
    for (layer, allowed) in LAYERS {
        let files = files(&source().join(layer));
        assert!(!files.is_empty(), "{layer} has no files");
        for file in files {
            let found = upward(&program(&file), layer, allowed);
            wrong.extend(
                found
                    .into_iter()
                    .map(|what| format!("{}: {what}", file.display())),
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn every_module_of_the_library_is_a_layer() {
    let library = std::fs::read_to_string(source().join("lib.rs")).unwrap();
    let modules = library
        .lines()
        .filter_map(|line| line.strip_prefix("pub mod "));
    let modules: BTreeSet<&str> = modules.map(|name| name.trim_end_matches(';')).collect();
    assert_eq!(modules, LAYERS.iter().map(|(name, _)| *name).collect());
}

/// The check itself has to see every way to write a use.
#[test]
fn an_upward_use_is_found_however_it_is_written() {
    let link = LAYERS[1];
    for text in [
        "use crate::car::Elm;",
        "use crate::{common::hex, car::{Elm, Request}};",
        "fn f() { crate::app::cli::main(); }",
        "use crate::{\n    common::{hex, clean},\n    read,\n};",
    ] {
        assert_eq!(upward(text, link.0, link.1).len(), 1, "{text}");
    }
    assert!(upward("use crate::common::hex;", link.0, link.1).is_empty());
    assert!(upward("use crate::link::Line;", link.0, link.1).is_empty());
}

/// Nothing but a fixed command or a request that passed the guard may become a line, and nothing
/// but a change request may become a line that changes something.
#[test]
fn lines_for_the_adapter_are_made_in_one_place_each() {
    for (made, place) in [
        ("Line::new(", "car/command.rs"),
        ("ChangeLine::new(", "car/change_request.rs"),
    ] {
        let mut places = Vec::new();
        for file in files(&source()) {
            let text = program(&file);
            let mut uses = text.match_indices(made);
            let starts_here = |at: usize| !text[..at].ends_with(|c: char| c.is_alphanumeric());
            if uses.any(|(at, _)| starts_here(at)) {
                places.push(file.strip_prefix(source()).unwrap().to_owned());
            }
        }
        assert_eq!(places, [Path::new(place)], "{made}");
    }
}
