//! What of a reply may be written into a recording. The shape always stays, because it is what goes
//! wrong with adapters: which unit, how many bytes, which part of a long reply. The content stays only
//! where the request is known to give nothing personal and the reply belongs to it. Everything else that
//! could be a byte is written as "xx".

use super::frames::{frame, sender, unprefixed};
use crate::common::ZoneId;
use crate::knowledge::definitions::{data_looks_like_identity, is_identification};
use crate::knowledge::{CanId, Profile};
use std::collections::{BTreeMap, BTreeSet};
use std::iter::repeat_n;

#[derive(Clone)]
pub(super) struct Cover {
    /// The identifiers whose content may be seen: those that tell the kind of a unit or its part number.
    /// Settings may hold a name, a plate or a telephone, and nobody knows them all.
    shown: BTreeSet<ZoneId>,
    /// 29-bit identifiers were selected.
    extended: bool,
}

/// What a request asks for, as far as its reply is judged by it.
struct Asked {
    /// How a positive reply begins; empty for a command to the adapter.
    begin: Vec<u8>,
    /// Whether the content may be seen.
    open: bool,
}

/// What units fill unused bytes with. Anything else behind a message may be a rest of another one.
const FILLER: [u8; 5] = [0x00, 0x55, 0xAA, 0xCC, 0xFF];

impl Cover {
    pub fn new(profile: &Profile) -> Cover {
        let listed = profile.modules.iter().flat_map(|module| {
            let identify = module.identify.iter().copied();
            identify.filter(|&did| !module.marks_identity(did) && !is_identification(did))
        });
        Cover {
            shown: listed.collect(),
            extended: false,
        }
    }

    /// Takes note of a setting that changes how lines look.
    pub fn follow(&mut self, sent: &str) {
        match sent {
            "ATSP7" => self.extended = true,
            "ATSP6" | "ATZ" => self.extended = false,
            _ => {}
        }
    }

    fn asked(&self, sent: &str) -> Asked {
        let pairs = sent.as_bytes().chunks(2);
        let bytes: Option<Vec<u8>> = pairs
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
            .collect();
        let bytes = bytes
            .filter(|_| !sent.starts_with("AT"))
            .unwrap_or_default();
        let open = match bytes[..] {
            [0x22, high, low] => self.shown.contains(&u16::from_be_bytes([high, low])),
            // codes, live and kept values, test results and sessions
            [0x01..=0x03 | 0x06 | 0x07 | 0x0A | 0x10 | 0x19, ..] => true,
            // Of what a car says about itself only the list of what there is.
            [0x09, kind] => kind.is_multiple_of(0x20),
            _ => false,
        };
        let repeated = match bytes.first() {
            Some(0x02 | 0x22) => 3,
            Some(0x01 | 0x06 | 0x09 | 0x10 | 0x19) => 2,
            _ => 1,
        };
        let begin = bytes.iter().take(repeated).enumerate();
        let begin = begin.map(|(at, byte)| match at {
            0 => byte.wrapping_add(0x40),
            _ => *byte,
        });
        Asked {
            begin: begin.collect(),
            open,
        }
    }

    /// The lines of one reply as they are written down.
    pub fn reply(&self, sent: &str, lines: &[&[u8]]) -> Vec<String> {
        let mut asked = self.asked(sent);
        let (covered, seen) = self.lines(sent, &asked, lines);
        // A vehicle number is noticed whatever it came as an answer to.
        if !seen
            .values()
            .any(|content| data_looks_like_identity(content))
        {
            return covered;
        }
        asked.open = false;
        self.lines(sent, &asked, lines).0
    }

    /// Gives the lines, and the content of each unit that can be seen in them.
    fn lines(
        &self,
        sent: &str,
        asked: &Asked,
        lines: &[&[u8]],
    ) -> (Vec<String>, BTreeMap<CanId, Vec<u8>>) {
        let mut seen: BTreeMap<CanId, Vec<u8>> = BTreeMap::new();
        // How many more bytes of a long reply that may be seen each unit has to send.
        let mut due: BTreeMap<CanId, usize> = BTreeMap::new();
        let mut covered = Vec::new();
        for line in lines {
            let text = String::from_utf8_lossy(line);
            let text = match unprefixed(text.trim()) {
                "" => text.into_owned(),
                rest => match frame(rest.trim_end_matches('>'), self.extended) {
                    Ok((id, bytes)) => {
                        let visible = visible(asked, &bytes, due.entry(id).or_default());
                        // Without the numbers and lengths, which would stand between the parts.
                        let long = bytes.first().is_some_and(|b| b >> 4 == 1);
                        let header = if long { 2 } else { 1 };
                        let content = bytes.iter().zip(&visible).skip(header);
                        let content = content.filter(|(_, visible)| **visible);
                        let of_unit = seen.entry(id).or_default();
                        of_unit.extend(content.map(|(byte, _)| *byte));
                        // An identifier of 29 bits is shown as four pairs or as one word.
                        let words = rest.trim_end_matches('>').split_whitespace().count();
                        let id_words = words.saturating_sub(bytes.len());
                        let hidden = repeat_n(true, id_words).chain(visible);
                        by_word(&text, rest, hidden)
                    }
                    Err(_) => {
                        // Nobody knows whose line it was, so no long reply goes on after it.
                        due.clear();
                        let id = sender(rest, self.extended).map(|id| id.to_string());
                        loose(&text, |word| word == sent || Some(word) == id.as_deref())
                    }
                },
            };
            covered.push(escaped(&text));
        }
        (covered, seen)
    }
}

fn is_filler(bytes: Option<&[u8]>) -> bool {
    let mut bytes = bytes.unwrap_or_default().iter();
    bytes.all(|byte| FILLER.contains(byte))
}

/// Which bytes of one frame may be seen.
fn visible(asked: &Asked, bytes: &[u8], due: &mut usize) -> Vec<bool> {
    let first = bytes.first().copied().unwrap_or_default();
    let low = usize::from(first & 0x0F);
    let (header, length) = match (first >> 4, bytes.get(1)) {
        (0, _) => (1, low),
        (1, Some(&second)) => (2, low << 8 | usize::from(second)),
        (2, _) => {
            // The number of the part. Its content belongs to a first part that could be seen.
            let content = bytes.get(1..).unwrap_or_default();
            let used = content.len().min(*due);
            *due = due.saturating_sub(used);
            let clean = used > 0 && is_filler(content.get(used..));
            let content = (0..content.len()).map(|at| at < used || clean);
            return std::iter::once(true).chain(content).collect();
        }
        _ => return vec![false; bytes.len()],
    };
    *due = 0;
    let message = bytes.get(header..).unwrap_or_default();
    let refused = |service: &u8| {
        let service = service.wrapping_sub(0x40);
        length == 3 && message.starts_with(&[0x7F, service])
    };
    let refused = asked.begin.first().is_some_and(refused);
    let belongs = !asked.begin.is_empty() && message.starts_with(&asked.begin);
    let open = refused || (belongs && asked.open);
    if open && header == 2 {
        *due = length.saturating_sub(message.len());
    }
    let clean = is_filler(message.get(length..));
    let mut same = true;
    let content = message.iter().enumerate().map(|(at, byte)| {
        same = same && asked.begin.get(at) == Some(byte);
        match at < length {
            true => open || same,
            false => open && clean,
        }
    });
    // A second byte that is a letter or a digit is no length but a byte that lost its place.
    let start = [true, open || length & 0xFF < 0x30];
    start.into_iter().take(header).chain(content).collect()
}

/// The words of `rest` in `text`, each as it is or hidden.
fn by_word(text: &str, rest: &str, visible: impl Iterator<Item = bool>) -> String {
    let start = text.find(rest).unwrap_or_default();
    let (before, words) = text.split_at_checked(start).unwrap_or(("", text));
    let mut visible = visible;
    let words = words.split_inclusive(char::is_whitespace).map(|word| {
        let is_blank = word.trim().is_empty();
        match is_blank || visible.next().unwrap_or(false) {
            true => word.to_owned(),
            false => hidden(word),
        }
    });
    before
        .chars()
        .chain(words.collect::<String>().chars())
        .collect()
}

/// Words of an adapter that have digits in them, or could be read as bytes.
const WORDS: [&str; 3] = ["ELM327", "RS232", "FB"];

/// Whether a word outside a frame says nothing about a car: letters only, a version or a voltage.
fn is_harmless(word: &str) -> bool {
    let bare = word.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    let number = bare.trim_matches(['v', 'V']);
    let digits = number.bytes().filter(u8::is_ascii_digit).count();
    let is_number = number.contains('.')
        && digits <= 4
        && number.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let is_word = bare.chars().all(|c| c.is_ascii_alphabetic())
        && !bare.bytes().all(|b| b.is_ascii_hexdigit());
    let code = bare.strip_prefix("ERR").unwrap_or("?");
    let is_code = code.len() == 2 && code.bytes().all(|b| b.is_ascii_digit());
    bare.is_empty() || is_code || WORDS.contains(&bare) || is_number || is_word
}

/// A line that is no frame. Known words stay. Everything else could be bytes, or a number that somebody
/// gave the adapter.
fn loose(text: &str, known: impl Fn(&str) -> bool) -> String {
    let is_end = |c: char| c.is_whitespace() || c == '<' || c == '>';
    let words = text.split_inclusive(is_end);
    let words = words.map(
        |word| match known(word.trim_end_matches(is_end)) || is_harmless(word) {
            true => word.to_owned(),
            false => hidden(word),
        },
    );
    words.collect()
}

/// Puts "x" for each letter and digit.
fn hidden(word: &str) -> String {
    let hide = |c: char| if c.is_alphanumeric() { 'x' } else { c };
    word.chars().map(hide).collect()
}

/// One line of the file for one line of the adapter, whatever is in it.
fn escaped(text: &str) -> String {
    let one = |c: char| match c {
        '\r' => "\\r".to_owned(),
        ' '..='~' if c != '\\' => c.to_string(),
        _ => format!("\\u{{{:x}}}", u32::from(c)),
    };
    text.chars().map(one).collect()
}
