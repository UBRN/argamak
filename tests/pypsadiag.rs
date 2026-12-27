//! Optional: every definition of a PyPSADiag checkout against every sample
//! reading in it. Skipped unless ARGAMAK_PYPSADIAG_DIR is set. The samples
//! hold identity data, so only counts are printed, never a value or a name.

use argamak::common::parse_zone_id;
use argamak::knowledge::definitions::load_definitions;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, extension, out);
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
}

/// "A001,0102,name" lines; refused zones have words in place of the data.
fn sample(path: &Path) -> BTreeMap<u16, Vec<u8>> {
    // Some samples are not UTF-8 in their names column.
    let text = std::fs::read(path).expect("a listed sample can be read");
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| {
            let mut columns = line.split(',');
            let did = parse_zone_id(columns.next()?)?;
            let hex = columns.next()?.as_bytes();
            if hex.is_empty() || hex.len() % 2 != 0 || !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let data = hex
                .chunks(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                .collect::<Option<Vec<u8>>>()?;
            Some((did, data))
        })
        .collect()
}

#[test]
fn every_definition_reads_every_sample_without_panic() {
    let Some(root) = std::env::var_os("ARGAMAK_PYPSADIAG_DIR").map(PathBuf::from) else {
        return;
    };
    let mut definitions = Vec::new();
    files(&root.join("json"), "json", &mut definitions);
    definitions.sort();
    let mut samples = Vec::new();
    files(&root.join("simu"), "csv", &mut samples);
    files(&root.join("csv"), "csv", &mut samples);
    samples.sort();
    assert!(!definitions.is_empty() && !samples.is_empty());

    // The samples whose unit is known, with the definitions written for it.
    let own = [
        ("BSI2010_EV.csv", "BSI2010.json"),
        ("RCC.csv", "RCC.json"),
        ("ESP90.csv", "ESP90.json"),
        ("CVM3.csv", "CVM3.json"),
        ("MATT.csv", "MATT2010.json"),
    ];
    let named = |path: &Path| path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
    let (mut refused, mut all, mut matched) = (0u32, [0u32; 2], [0u32; 2]);
    for definition in &definitions {
        let Ok(file) = load_definitions(&root, definition) else {
            refused += 1;
            continue;
        };
        for path in &samples {
            let pair = (named(path), named(definition));
            let is_own = own
                .iter()
                .any(|(s, d)| pair.0.as_deref() == Some(*s) && pair.1.as_deref() == Some(*d));
            for (did, data) in sample(path) {
                let Some(zone) = file.zones.get(&did) else {
                    continue;
                };
                for field in zone.decode(&data) {
                    let at = usize::from(field.decoded.is_none());
                    all[at] += 1;
                    if is_own {
                        matched[at] += 1;
                    }
                }
            }
        }
    }
    println!(
        "definitions: {} ({refused} refused), samples: {}",
        definitions.len(),
        samples.len()
    );
    println!("all pairs: {} decoded, {} not", all[0], all[1]);
    println!(
        "own definitions: {} decoded, {} not",
        matched[0], matched[1]
    );
    // For PyPSADiag commit 99940eb. Another commit may rightly give others.
    assert_eq!((definitions.len(), refused, samples.len()), (53, 10, 12));
    assert_eq!((all, matched), ([9738, 4372], [799, 63]), "counts changed");
}
