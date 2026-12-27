//! The documents are what most people read first, so what they claim is checked where a program can
//! check it: links lead somewhere, the examples in docs/TRY.md print what they say, and the warning
//! about old cars is there.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap()
}

const DOCUMENTS: [&str; 9] = [
    "README.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "THIRD_PARTY.md",
    "docs/DESIGN.md",
    "docs/KNOWLEDGE.md",
    "docs/SAFETY.md",
    "docs/TRY.md",
    ".github/ISSUE_TEMPLATE/car-test-report.yml",
];

#[test]
fn links_inside_the_repository_lead_somewhere() {
    for name in DOCUMENTS.iter().filter(|name| name.ends_with(".md")) {
        let text = read(name);
        let folder = root().join(name).parent().unwrap().to_path_buf();
        for link in text.split("](").skip(1) {
            let link = link.split(')').next().unwrap();
            if link.starts_with("http") || link.starts_with('#') {
                continue;
            }
            let file: PathBuf = folder.join(link.split('#').next().unwrap());
            assert!(file.exists(), "{name}: {link}");
        }
    }
}

#[test]
fn cars_that_must_not_be_connected_are_named_first_thing() {
    for name in ["README.md", "docs/SAFETY.md"] {
        let text = read(name);
        assert!(
            text.contains("4Runner") && text.contains("bar.ca.gov"),
            "{name}"
        );
    }
}

#[test]
fn no_document_has_a_long_dash() {
    for name in DOCUMENTS {
        assert!(!read(name).contains('\u{2014}'), "{name}");
    }
}

fn is_command(block: &[String]) -> bool {
    block[0].starts_with("./target/release/argamak")
}

/// The indented blocks of docs/TRY.md that start with the program, each with the block after it.
fn examples(text: &str) -> Vec<(String, Vec<String>)> {
    let mut blocks: Vec<Vec<String>> = vec![vec![]];
    for line in text.lines() {
        match line.strip_prefix("    ") {
            Some(code) => blocks.last_mut().unwrap().push(code.to_owned()),
            None if line.is_empty() || blocks.last().unwrap().is_empty() => blocks.push(vec![]),
            None => blocks.extend([vec![], vec!["(text)".to_owned()], vec![]]),
        }
    }
    blocks.retain(|block| !block.is_empty());
    blocks
        .windows(2)
        // A command that is followed by another command shows no output.
        .filter(|pair| is_command(&pair[0]) && !is_command(&pair[1]) && pair[1][0] != "(text)")
        .map(|pair| (pair[0].join(" "), pair[1].clone()))
        .collect()
}

/// A line with "..." is right when it starts and ends as shown.
fn alike(shown: &str, printed: &str) -> bool {
    match shown.split_once("...") {
        Some((start, end)) => printed.starts_with(start) && printed.ends_with(end),
        None => shown == printed,
    }
}

#[test]
fn the_examples_print_what_the_page_says() {
    let store = std::env::temp_dir().join(format!("argamak-try-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store);
    let examples = examples(&read("docs/TRY.md"));
    assert!(examples.len() >= 6, "{}", examples.len());
    for (command, shown) in examples {
        let output = Command::new(env!("CARGO_BIN_EXE_argamak"))
            .current_dir(root())
            .env("ARGAMAK_STORE", &store)
            .env_remove("ARGAMAK_ZONES_DIR")
            .args(command.split_whitespace().skip(1))
            .output()
            .unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        let printed: Vec<&str> = printed.lines().collect();
        assert_eq!(printed.len(), shown.len(), "{command}: {printed:#?}");
        for (shown, printed) in shown.iter().zip(printed) {
            assert!(
                alike(shown, printed),
                "{command}\nshown:   {shown}\nprinted: {printed}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&store);
}
