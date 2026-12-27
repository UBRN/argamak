//! Reads the report that `collect.sh` printed. Anybody may have edited it, so everything about its
//! form is checked, and an error names a line and quotes nothing of it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

const MAX_BYTES: u64 = 64 * 1024;
const MAX_VALUE_CHARS: usize = 1024;
const NAME: &str = "argamak-headunit-report ";
const VERSION: &str = "1";

/// Every key that a report of this version has.
const KEYS: [&str; 14] = [
    "machine",
    "cpu_features",
    "kernel",
    "usb",
    "i2c0",
    "ncm",
    "tun",
    "libc",
    "software",
    "wifi",
    "apple_rule",
    "root_mode",
    "free_system_kb",
    "free_data_kb",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Ok,
    Absent,
    Failed,
}

pub(super) struct Report {
    records: BTreeMap<String, (Status, String)>,
    /// The last line is missing or does not count the records that are there.
    pub cut_off: bool,
    /// How many keys are not known, and the line of the first of them.
    pub unknown_keys: usize,
    pub first_unknown_line: Option<usize>,
}

impl Report {
    /// `None` when the report has nothing about this key.
    pub fn status(&self, key: &str) -> Option<Status> {
        self.records.get(key).map(|(status, _)| *status)
    }

    /// Whether a key that was read has nothing with it at all.
    pub fn value_is_empty(&self, key: &str) -> bool {
        self.records
            .get(key)
            .is_some_and(|(_, value)| value.is_empty())
    }

    /// The value of a key that was read; empty for a key that only says that something is there.
    pub fn value(&self, key: &str) -> Option<&str> {
        match self.records.get(key) {
            Some((Status::Ok, value)) => Some(value.trim()),
            _ => None,
        }
    }
}

const AGAIN: &str = "Collect it again with `headunit collect` on the head unit";

pub(super) fn load(path: &Path) -> Result<Report, String> {
    let unread = |e: std::io::Error| format!("the report cannot be read: {e}. {AGAIN}");
    // Only a plain file: a pipe or a device would never end.
    if !std::fs::metadata(path).map_err(unread)?.is_file() {
        return Err(format!("the report is not a file. {AGAIN}"));
    }
    let mut bytes = Vec::new();
    let limit = MAX_BYTES.saturating_add(1);
    std::fs::File::open(path)
        .and_then(|file| file.take(limit).read_to_end(&mut bytes))
        .map_err(unread)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!(
            "the file is larger than 64 KiB, so it is no report. {AGAIN}"
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("the file is not UTF-8 text, so it is no report. {AGAIN}"))?;
    parse(&text)
}

/// The number of records that the last line gives; `None` when the line is not the last line.
fn count_of(line: &str) -> Option<&str> {
    let count = line.strip_prefix("end ")?;
    let number = !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit());
    number.then_some(count)
}

fn parse(text: &str) -> Result<Report, String> {
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let ends_with_a_break = text.ends_with('\n');
    if ends_with_a_break {
        lines.pop();
    }
    let mut lines = lines.into_iter().peekable();
    let first = lines.next().unwrap_or_default();
    match first.strip_prefix(NAME) {
        Some(VERSION) => {}
        Some(_) => {
            return Err(
                "the report has a version that this argamak does not read: update argamak, or \
                 collect the report with this one"
                    .into(),
            );
        }
        None => return Err(format!("the file is not a report of a head unit. {AGAIN}")),
    }

    let mut records = BTreeMap::new();
    let mut unknown = BTreeSet::new();
    let mut counted = None;
    // The first line after the name of the format is line 2.
    let mut numbers = 2_usize..;
    while let (Some(line), Some(number)) = (lines.next(), numbers.next()) {
        let broken = |what: &str| Err(format!("line {number} of the report {what}. {AGAIN}"));
        if counted.is_some() {
            match line.is_empty() {
                true => continue,
                false => return broken("comes after its last line"),
            }
        }
        if let Some(count) = count_of(line) {
            counted = Some(count.parse::<usize>().ok());
            continue;
        }
        // A line without its line break may be cut in the middle, and half a value is a wrong value.
        if !ends_with_a_break && lines.peek().is_none() {
            break;
        }
        let mut parts = line.split('\t');
        let (Some(key), Some(status), Some(value), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return broken("is not a key, a status and a value with tabs between");
        };
        let status = match status {
            "ok" => Status::Ok,
            "absent" => Status::Absent,
            "failed" => Status::Failed,
            _ => return broken("has a status that is not ok, absent or failed"),
        };
        if key.is_empty() {
            return broken("has no key");
        }
        if status != Status::Ok && !value.is_empty() {
            return broken("gives a value for something that was not read");
        }
        if value.chars().count() > MAX_VALUE_CHARS {
            return broken("has a value that is too long");
        }
        if !KEYS.contains(&key) {
            unknown.insert(number);
        }
        let record = (status, value.to_owned());
        if records.insert(key.to_owned(), record).is_some() {
            return broken("repeats a key");
        }
    }
    let cut_off = counted != Some(Some(records.len()));
    Ok(Report {
        records,
        cut_off,
        unknown_keys: unknown.len(),
        first_unknown_line: unknown.first().copied(),
    })
}
