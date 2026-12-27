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

/// How deep the module of a file is: 1 for `link/mod.rs`, 2 for `link/serial.rs`.
fn depth(file: &Path) -> usize {
    let parts = file.strip_prefix(source()).unwrap().components().count();
    parts - usize::from(file.ends_with("mod.rs"))
}

/// Every use of a layer that `allowed` does not name. `depth` is that of the file: as many `super::`
/// lead to the same place as `crate::`.
fn upward(text: &str, (layer, allowed): (&str, &[&str]), depth: usize) -> Vec<String> {
    let known: Vec<&str> = LAYERS.iter().map(|(name, _)| *name).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let way_out = "super::".repeat(depth);
    let named = used(&text.replace(&way_out, "crate::"));
    let named = named
        .into_iter()
        .filter(|name| name != layer && !allowed.contains(&name.as_str()))
        .map(|name| match known.contains(&name.as_str()) {
            true => format!("{layer} uses {name}"),
            false => format!("{layer} uses {name}, which is no layer"),
        });
    // Ways to write a use that would hide what it names. Nobody needs them.
    let uses = text.split(';').filter_map(|part| part.split_once("use "));
    let hiding = uses.map(|(_, path)| path).filter(|path| {
        let in_a_group = path
            .split_once('{')
            .is_some_and(|(_, group)| group.contains("super::"));
        in_a_group || path.contains("crate as ") || path.contains("super as ")
    });
    let hiding = hiding.map(|path| format!("{layer} hides what it uses in \"use {path}\""));
    named.chain(hiding).collect()
}

#[test]
fn no_layer_reaches_upward() {
    let mut wrong = Vec::new();
    for (layer, allowed) in LAYERS {
        let files = files(&source().join(layer));
        assert!(!files.is_empty(), "{layer} has no files");
        for file in files {
            let found = upward(&program(&file), (layer, allowed), depth(&file));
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
        "use super::super::read as upward;",
        "fn f() { super::super::car::SENSORS.len(); }",
        "use super::{Line, super::car::Elm};",
        "use crate as top;",
        "use super::super as top;",
    ] {
        assert_eq!(upward(text, link, 2).len(), 1, "{text}");
    }
    for fine in [
        "use crate::common::hex;",
        "use crate::link::Line;",
        "use super::{Line, serial::Serial as Port};",
        "use super::super::common::hex;",
    ] {
        assert_eq!(upward(fine, link, 2), [""; 0], "{fine}");
    }
    // From a deeper file the same words stay inside the layer.
    assert_eq!(upward("use super::super::ble;", link, 3), [""; 0]);
}

/// Every place that makes a line for the adapter, or that gives its type another name.
fn makes(text: &str, line: &str) -> bool {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.match_indices(line).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + line.len()..]);
        let is_word = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let statement = before.rsplit([';', '{', '}']).next().unwrap_or_default();
        let renamed =
            after.starts_with(" as ") || (after.starts_with(';') && statement.contains("type "));
        is_word && (after.starts_with("::new") || after.starts_with('(') || renamed)
    })
}

/// The files, below `src`, in which `is_there` finds something.
fn places(is_there: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = files(&source());
    found.retain(|file| is_there(&program(file)));
    let short = |file: PathBuf| file.strip_prefix(source()).unwrap().to_owned();
    let mut found: Vec<PathBuf> = found.into_iter().map(short).collect();
    found.sort();
    found
}

/// Nothing but a fixed command or a request that passed the guard may become a line, and nothing
/// but a change request may become a line that changes something.
#[test]
fn lines_for_the_adapter_are_made_in_one_place_each() {
    // The types themselves are written down in link/mod.rs.
    for (made, place) in [
        ("Line", "car/command.rs"),
        ("ChangeLine", "car/change_request.rs"),
    ] {
        let places = places(|text| makes(text, made));
        let expected = [Path::new(place), Path::new("link/mod.rs")];
        assert_eq!(places, expected, "{made}");
    }
}

#[test]
fn a_line_is_found_however_it_is_made() {
    for text in [
        "Line::new(text)",
        "Some(text).map(crate::link::Line::new)",
        "use crate::link::Line as Raw;",
        "type Raw = crate::link::Line;",
        "super::Line(text)",
    ] {
        assert!(makes(text, "Line"), "{text}");
    }
    for text in [
        "ChangeLine::new(text)",
        "use crate::link::Line;",
        "fn send(&mut self, line: &Line) {}",
    ] {
        assert!(!makes(text, "Line"), "{text}");
    }
}

/// The compiler keeps other layers from making a link that takes changes. Inside this layer only
/// this test does.
#[test]
fn only_the_simulator_takes_changes() {
    let takes = places(|text| text.contains("ChangeTransport for "));
    assert_eq!(takes, [Path::new("link/sim/mod.rs")]);
    assert_eq!(
        places(|text| text.contains("Sealed for ")),
        [Path::new("link/mod.rs")]
    );
    let link = program(&source().join("link/mod.rs"));
    let sealed: Vec<&str> = link.matches("Sealed for ").collect();
    assert!(sealed.len() == 1 && link.contains("Sealed for crate::link::sim::Simulator {}"));
}

/// `src/lib.rs` forbids what can crash. An exception has to be `expect` with a reason, for arithmetic
/// that is proven, and nothing else.
#[test]
fn nothing_opts_out_of_the_rule_against_crashes() {
    let library = std::fs::read_to_string(source().join("lib.rs")).unwrap();
    for lint in [
        "unwrap_used",
        "expect_used",
        "panic",
        "indexing_slicing",
        "unreachable",
    ] {
        assert!(library.contains(&format!("clippy::{lint}")), "{lint}");
    }
    for file in files(&source()) {
        let text = program(&file).split_whitespace().collect::<String>();
        assert!(!text.contains("allow("), "{}", file.display());
        for part in text.split("[expect(").skip(1) {
            let reasoned = part.starts_with("clippy::arithmetic_side_effects,reason=\"");
            assert!(reasoned, "{}", file.display());
        }
    }
}
