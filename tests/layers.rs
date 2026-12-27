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
    without_comments(text)
}

/// A comment begins with two strokes outside a string.
fn without_comments(text: &str) -> String {
    let code = |line: &'_ str| -> String {
        let (mut quoted, mut escaped, mut code) = (false, false, String::new());
        for c in line.chars() {
            if !quoted && c == '/' && code.ends_with('/') {
                code.pop();
                break;
            }
            // '"' alone is a character, not the start of a string.
            let begins = c == '"' && !escaped && !code.ends_with('\'');
            quoted ^= begins;
            escaped = c == '\\' && !escaped;
            code.push(c);
        }
        code
    };
    text.lines().map(code).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_comment_is_not_looked_for_in_a_string() {
    assert_eq!(without_comments("a(); // b"), "a(); ");
    assert_eq!(without_comments("\"//\" => f(), // b"), "\"//\" => f(), ");
    assert_eq!(without_comments("x == '\"'; // b"), "x == '\"'; ");
    assert_eq!(without_comments("\"\\\"//\" + c // b"), "\"\\\"//\" + c ");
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

/// Every use of a type for a line that is not one of the two harmless ones: naming it in a `use`, and
/// taking one by reference. Rust has many ways to make a value, so the list is of what is fine.
fn other_uses(text: &str, line: &str) -> Vec<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found = Vec::new();
    for (at, _) in text.match_indices(line) {
        let (before, after) = (&text[..at], &text[at + line.len()..]);
        let part = |c: char| c.is_alphanumeric() || c == '_';
        if before.ends_with(part) || after.starts_with(part) {
            continue;
        }
        let statement = before
            .rsplit([';', '}'])
            .next()
            .unwrap_or_default()
            .trim_start();
        let named = statement.starts_with("use ") || statement.starts_with("pub use ");
        let named = named && after.starts_with([';', ',', '}']);
        let taken = before.ends_with('&') && after.starts_with([')', ',']);
        if !named && !taken {
            let start = before.char_indices().rev().nth(30).map_or(0, |(i, _)| i);
            let end = after.char_indices().nth(20).map_or(after.len(), |(i, _)| i);
            found.push(format!("{}{line}{}", &before[start..], &after[..end]));
        }
    }
    found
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
    for (made, place, uses) in [
        (
            "Line",
            "car/command.rs",
            ["-> Line {", "Line::new(match self {"],
        ),
        (
            "ChangeLine",
            "car/change_request.rs",
            ["-> ChangeLine {", "ChangeLine::new(digits(&self"],
        ),
    ] {
        // The types themselves are written down in link/line.rs.
        let expected = [Path::new(place), Path::new("link/line.rs")];
        assert_eq!(
            places(|text| !other_uses(text, made).is_empty()),
            expected,
            "{made}"
        );
        let found = other_uses(&program(&source().join(place)), made);
        assert_eq!(found.len(), uses.len(), "{found:#?}");
        for (found, expected) in found.iter().zip(uses) {
            assert!(found.contains(expected), "{found}");
        }
    }
}

/// The text of a line is private to its file, so this is all that can be done with one. A way to turn
/// something else into a line would be one more `impl`, `fn` or `derive`.
#[test]
fn a_line_has_one_constructor_and_no_other_way_in() {
    let text = program(&source().join("link/line.rs"));
    let found: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            ["impl", "#[", "#!["]
                .iter()
                .any(|start| line.starts_with(start))
                || line.contains("fn ")
                || line.contains("struct ")
                || line.contains('!')
        })
        .filter(|line| !line.contains("format!"))
        .collect();
    assert_eq!(
        found,
        [
            "#[derive(Clone, Debug, PartialEq, Eq)]",
            "pub struct Line(String);",
            "impl Line {",
            "pub(crate) fn new(text: String) -> Line {",
            "pub fn text(&self) -> &str {",
            "pub(super) fn wire(&self) -> Vec<u8> {",
            "#[derive(Clone, Debug, PartialEq, Eq)]",
            "pub struct ChangeLine(String);",
            "impl ChangeLine {",
            "pub(crate) fn new(text: String) -> ChangeLine {",
            "pub fn text(&self) -> &str {",
        ]
    );
}

#[test]
fn a_line_is_found_however_it_is_made() {
    for text in [
        "Line::new(text)",
        "Some(text).map(crate::link::Line::new)",
        "use crate::link::Line as Raw;",
        "use crate::link::{Line as Raw, Transport};",
        "type Raw = crate::link::Line;",
        "super::Line(text)",
        "<crate::link::Line>::new(text.to_owned())",
        "impl From<String> for Line { fn from(text: String) -> Line { Line(text) } }",
        "let line: Line = text.to_owned().into();",
        "text.parse::<Line>()",
        "send(&Line::new(text))",
        "Line { 0: text }",
        "struct Hidden(Line);",
        "macro_rules! raw { () => { Line } }",
        "fn f(line: &mut Line) {}",
    ] {
        assert!(!other_uses(text, "Line").is_empty(), "{text}");
    }
    for text in [
        "ChangeLine::new(text)",
        "use crate::link::Line;",
        "pub use line::{ChangeLine, Line};",
        "use super::{Line, Transport};",
        "fn send(&mut self, line: &Line) {}",
        "send: impl FnOnce(&Line, u8)",
    ] {
        assert_eq!(other_uses(text, "Line"), [""; 0], "{text}");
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
    let lints: Vec<&str> = library
        .lines()
        .filter_map(|l| l.trim().strip_prefix("clippy::"))
        .collect();
    let lints: Vec<&str> = lints
        .iter()
        .map(|lint| lint.trim_end_matches(','))
        .collect();
    let wanted = [
        "arithmetic_side_effects",
        "exit",
        "expect_used",
        "get_unwrap",
        "indexing_slicing",
        "let_underscore_must_use",
        "panic",
        "panic_in_result_fn",
        "print_stderr",
        "print_stdout",
        "string_slice",
        "todo",
        "unimplemented",
        "unreachable",
        "unused_result_ok",
        "unwrap_in_result",
        "unwrap_used",
    ];
    assert_eq!(lints, wanted);
    for file in files(&source()) {
        if file.ends_with("check.rs")
            || file.ends_with("tests.rs")
            || file.components().any(|part| part.as_os_str() == "tests")
        {
            continue; // built for tests only
        }
        let text = program(&file).split_whitespace().collect::<String>();
        let place = file.display();
        assert!(!text.contains("allow("), "{place}");
        assert!(
            !text.contains("assert!(") && !text.contains("assert_"),
            "{place}"
        );
        for part in text.split("expect(clippy::").skip(1) {
            assert!(
                part.starts_with("arithmetic_side_effects,reason=\""),
                "{place}"
            );
        }
    }
    // The program itself is one call into the library, and there is no other program.
    let main = std::fs::read_to_string(source().join("main.rs")).unwrap();
    assert!(main.lines().count() <= 6 && !source().join("bin").exists());
}
