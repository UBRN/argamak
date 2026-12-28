//! The records of a folder of real exchanges, and what an adapter showed in each of them.

use argamak::car::Request;
use argamak::knowledge::CanId;
use serde::Deserialize;
use std::path::Path;

/// One request and what came back. A record has more than this; only what is used here is read.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Record {
    /// The file it stands in.
    #[serde(skip)]
    pub file: String,
    pub id: String,
    /// "elm327" and "candump" show frames.
    pub transport: Option<String>,
    pub request: Option<String>,
    /// Who was asked, where the source says so: the address byte of a unit, or the two identifiers.
    pub unit_address: Option<String>,
    pub tx: Option<String>,
    pub rx: Option<String>,
    pub lines: Option<Vec<String>>,
    pub car: Option<String>,
    pub model_year: Option<serde_json::Value>,
}

/// Every complete record, and how many lines are none.
pub fn load(dir: &Path) -> (Vec<Record>, usize) {
    let entries = std::fs::read_dir(dir).expect("the recordings folder can be listed");
    let paths = entries.flatten().map(|entry| entry.path());
    let mut paths: Vec<_> = paths
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    paths.sort();
    let (mut records, mut skipped) = (Vec::new(), 0);
    for path in paths {
        let text = std::fs::read(&path).expect("a listed file can be read");
        for line in String::from_utf8_lossy(&text).lines() {
            match serde_json::from_str::<Record>(line) {
                Ok(record) => records.push(Record {
                    file: path.display().to_string(),
                    ..record
                }),
                Err(_) => skipped += 1,
            }
        }
    }
    (records, skipped)
}

/// Whom the question went to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Asked {
    /// The whole car, as in standard OBD.
    Car,
    /// One unit that answers on this identifier.
    Unit(CanId),
    /// One unit behind the identifier that many share, by its address byte.
    Address(u8),
}

impl Asked {
    /// Who alone may answer.
    pub fn only(self) -> Option<CanId> {
        match self {
            Asked::Car => None,
            Asked::Unit(id) => Some(id),
            Asked::Address(byte) => Some(CanId::standard(0x600 + u16::from(byte))),
        }
    }
}

pub fn bytes(text: &str) -> Option<Vec<u8>> {
    let digits: String = text.split_ascii_whitespace().collect();
    if !digits.len().is_multiple_of(2) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = digits.as_bytes().chunks(2);
    let pairs = pairs.map(|pair| std::str::from_utf8(pair).ok());
    pairs.map(|p| u8::from_str_radix(p?, 16).ok()).collect()
}

/// One frame as it is shown: an identifier of 11 bits and up to eight bytes, with or without spaces, or as a
/// program that listens to the bus writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub id: CanId,
    pub data: Vec<u8>,
}

impl Frame {
    fn read(line: &str) -> Option<Frame> {
        let line = line.strip_prefix("SEARCHING...").unwrap_or(line).trim();
        let (id, data) = match line.split_once('#') {
            Some((before, data)) => (before.split_ascii_whitespace().last()?, data),
            None => line.split_at_checked(3)?,
        };
        let id = CanId::parse(id).filter(|id| !id.is_extended())?;
        let data = bytes(data).filter(|data| (1..=8).contains(&data.len()))?;
        Some(Frame { id, data })
    }

    /// As an adapter shows it that was set up by this program.
    pub fn line(&self) -> String {
        let data: Vec<String> = self.data.iter().map(|b| format!("{b:02X}")).collect();
        format!("{} {}", self.id, data.join(" "))
    }
}

/// What came back, line by line, without what the tool that wrote it down put around it.
pub struct Shown {
    pub lines: Vec<String>,
    pub frames: Vec<Frame>,
}

/// The part of a written line that came from the adapter. `None` for what went to it.
fn received(line: &str) -> Option<String> {
    // 2026-01-01T00:00:00Z RX "7E8 03 7F 22 78 \r"
    for (mark, came) in [(" RX \"", true), (" TX \"", false)] {
        if let Some(at) = line.find(mark) {
            let quoted = line.get(at + mark.len() - 1..)?;
            return serde_json::from_str(quoted).ok().filter(|_| came);
        }
    }
    let plain = |text: &str| text.replace("\\r", "\r").replace("\\n", "\n");
    // "   1.886  >   0100\r" and "   2.046  <   7E8 06 41 00 ..."
    let timed = line.trim_start().split_once("  ");
    let timed = timed.filter(|(time, _)| time.parse::<f64>().is_ok());
    let line = timed.map_or(line, |(_, rest)| rest).trim_start();
    if line.starts_with('>') {
        return None;
    }
    Some(match line.strip_prefix('<') {
        Some(said) => plain(said.strip_prefix("   ").unwrap_or(said)),
        // Each line of the others is one of the adapter.
        None => plain(line) + "\r",
    })
}

impl Record {
    /// Nothing is concluded from who answered: a record that names nobody counts only when all that came is
    /// standard OBD.
    pub fn asked(&self, frames: &[Frame]) -> Option<Asked> {
        let standard = |frame: &Frame| frame.id.is_obd_answer();
        let own = self.rx.as_deref().and_then(CanId::parse);
        if let Some(&[address]) = self.unit_address.as_deref().and_then(bytes).as_deref() {
            let asked = Asked::Address(address);
            return Some(asked).filter(|asked| self.rx.is_none() || asked.only() == own);
        }
        let named = self.rx.as_deref().or(self.unit_address.as_deref());
        match named {
            None => frames.iter().all(standard).then_some(Asked::Car),
            Some(text) => match CanId::parse(text) {
                // The engine unit and its like are asked with the whole car.
                Some(id) if id.is_obd_answer() || id == CanId::standard(0x7E0) => Some(Asked::Car),
                Some(id) if text.len() == 3 => Some(Asked::Unit(id)),
                _ => None,
            },
        }
    }

    /// The request in the form in which this program sends it: without the number of answers to wait for
    /// that may stand behind it, and with its own mask when it asks a module for fault codes.
    pub fn request(&self) -> Result<Request, String> {
        let text: String = self
            .request
            .iter()
            .flat_map(|r| r.split_whitespace())
            .collect();
        let even = text.get(..text.len() & !1).unwrap_or_default();
        let bytes = bytes(even).filter(|bytes| !bytes.is_empty());
        let bytes = bytes.ok_or("the request is not plain hexadecimal")?;
        if let [0x19, 0x02, _] = bytes[..] {
            return Ok(Request::module_codes());
        }
        Request::new(&bytes)
            .map_err(|_| format!("service {:02X} in a form that is not used", bytes[0]))
    }

    pub fn shown(&self) -> Shown {
        let text: String = self
            .lines
            .iter()
            .flatten()
            .filter_map(|l| received(l))
            .collect();
        let request: String = self
            .request
            .iter()
            .flat_map(|r| r.split_whitespace())
            .collect();
        let senders = [
            self.tx.as_deref().and_then(CanId::parse),
            CanId::parse("6F1"),
        ];
        let mut shown = Shown {
            lines: Vec::new(),
            frames: Vec::new(),
        };
        for line in text.split(['\r', '\n', '>']).map(str::trim) {
            // This program switches the echo off. Behind it may stand how many answers to wait for.
            let words: String = line.split_whitespace().collect();
            let behind = words.strip_prefix(&request).filter(|_| !request.is_empty());
            let echo = behind.is_some_and(|behind| behind.len() <= 1);
            match Frame::read(line) {
                Some(frame) if senders.contains(&Some(frame.id)) || is_question(frame.id) => {}
                Some(_) if echo => {}
                Some(frame) => {
                    shown.lines.push(frame.line());
                    shown.frames.push(frame);
                }
                None if line.is_empty() || echo => {}
                None => shown.lines.push(line.to_owned()),
            }
        }
        shown
    }

    /// One conversation with one car, as far as the record tells: its file and its car.
    pub fn conversation(&self) -> (String, String, String) {
        let year = self.model_year.as_ref().map(ToString::to_string);
        (
            self.file.clone(),
            self.car.clone().unwrap_or_default(),
            year.unwrap_or_default(),
        )
    }
}

/// The identifiers on which standard OBD asks.
fn is_question(id: CanId) -> bool {
    (0x7DF..=0x7E7).any(|value| id == CanId::standard(value))
}
