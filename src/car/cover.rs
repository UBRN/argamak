//! What of a reply may be written into a recording. The shape always stays, because it is what goes
//! wrong with adapters: which unit, how many bytes, which part of a long reply. The content stays only
//! where the request is known to give nothing personal and the reply belongs to it. Everything else that
//! could be a byte is written as "xx".

use super::frames::{Shape, frame, sender, unprefixed};
use super::reply::is_filler;
use crate::common::ZoneId;
use crate::knowledge::definitions::is_identification;
use crate::knowledge::{CanId, Profile};
use std::collections::{BTreeMap, BTreeSet};
use std::iter::repeat_n;

#[derive(Clone)]
pub(super) struct Cover {
    /// The identifiers whose content may be seen: those that tell the kind of a unit or its part number.
    /// Settings may hold a name, a plate or a telephone, and nobody knows them all.
    shown: BTreeSet<ZoneId>,
    /// How the lines of the units look.
    shape: Shape,
}

/// What a request asks for, as far as its reply is judged by it.
struct Asked {
    /// How a positive reply begins; empty for a command to the adapter.
    begin: Vec<u8>,
    /// Whether the content may be seen.
    open: bool,
}

/// So many characters in a row may be a piece of a vehicle number. Part numbers that look like that are
/// left out too: the end of a number that came late can stand behind anything.
const PIECE: usize = 3;

impl Cover {
    pub fn new(profile: &Profile) -> Cover {
        let listed = profile.modules.iter().flat_map(|module| {
            let identify = module.identify.iter().copied();
            identify.filter(|&did| !module.marks_identity(did) && !is_identification(did))
        });
        Cover {
            shown: listed.collect(),
            shape: Shape::default(),
        }
    }

    /// Takes note of a setting that changes how lines look.
    pub fn follow(&mut self, sent: &str) {
        match sent {
            "ATSP7" => self.shape.extended = true,
            "ATSP6" => self.shape.extended = false,
            "ATZ" => self.shape = Shape::default(),
            _ if sent.starts_with("ATCEA ") => self.shape.addressed = true,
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
        // A vehicle number is noticed whatever it came as an answer to, and however little of it.
        if !seen.values().any(|content| may_be_of_a_number(content)) {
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
        let mut due: BTreeMap<CanId, Due> = BTreeMap::new();
        let mut covered = Vec::new();
        for line in lines {
            let text = String::from_utf8_lossy(line);
            let text = match unprefixed(text.trim()) {
                "" => text.into_owned(),
                rest => match frame(rest.trim_end_matches('>'), &self.shape) {
                    Ok((id, bytes)) => {
                        let visible = visible(asked, &bytes, due.entry(id).or_default());
                        // Without the numbers and lengths, which would stand between the parts, and without
                        // what repeats the request.
                        let own = match bytes.first().map(|first| first >> 4) {
                            Some(0) => asked.begin.len().saturating_add(1),
                            Some(1) => asked.begin.len().saturating_add(2),
                            _ => 1,
                        };
                        let content = bytes.iter().zip(&visible).skip(own);
                        let content = content.filter(|(_, visible)| **visible);
                        let of_unit = seen.entry(id).or_default();
                        of_unit.extend(content.map(|(byte, _)| *byte));
                        // An identifier of 29 bits is shown as four pairs or as one word. The address
                        // behind it says nothing about a car either.
                        let words = rest.trim_end_matches('>').split_whitespace().count();
                        let id_words = words.saturating_sub(bytes.len());
                        let hidden = repeat_n(true, id_words).chain(visible);
                        by_word(&text, rest, hidden)
                    }
                    Err(_) => {
                        // Nobody knows whose line it was, so no long reply goes on after it.
                        due.clear();
                        let id = sender(rest, self.shape.extended).map(|id| id.to_string());
                        loose(&text, |word| word == sent || Some(word) == id.as_deref())
                    }
                },
            };
            covered.push(escaped(&text));
        }
        (covered, seen)
    }
}

/// What a unit still has to send of a long reply that may be seen.
#[derive(Default)]
struct Due {
    bytes: usize,
    /// The number of the next part.
    part: usize,
}

/// Whether something in these bytes can be a piece of a vehicle number: capital letters and digits.
fn may_be_of_a_number(bytes: &[u8]) -> bool {
    let mut runs = bytes.split(|b| !(b.is_ascii_uppercase() || b.is_ascii_digit()));
    runs.any(|run| run.len() >= PIECE)
}

/// Which bytes of one frame may be seen.
fn visible(asked: &Asked, bytes: &[u8], due: &mut Due) -> Vec<bool> {
    let first = bytes.first().copied().unwrap_or_default();
    let low = usize::from(first & 0x0F);
    let (header, length) = match (first >> 4, bytes.get(1)) {
        (0, _) => (1, low),
        (1, Some(&second)) => (2, low << 8 | usize::from(second)),
        (2, _) => {
            // The number of the part. Its content belongs to a first part that could be seen.
            let content = bytes.get(1..).unwrap_or_default();
            // After a gap it may be the end of another reply.
            if low != due.part {
                due.bytes = 0;
            }
            let used = content.len().min(due.bytes);
            due.bytes = due.bytes.saturating_sub(used);
            due.part = (low + 1) % 16;
            let clean = used > 0 && content.get(used..).is_none_or(is_filler);
            let content = (0..content.len()).map(|at| at < used || clean);
            return std::iter::once(true).chain(content).collect();
        }
        _ => return vec![false; bytes.len()],
    };
    *due = Due::default();
    let message = bytes.get(header..).unwrap_or_default();
    let refused = |service: &u8| {
        let service = service.wrapping_sub(0x40);
        length == 3 && message.starts_with(&[0x7F, service])
    };
    let refused = asked.begin.first().is_some_and(refused);
    let belongs = !asked.begin.is_empty() && message.starts_with(&asked.begin);
    let open = refused || (belongs && asked.open);
    if open && header == 2 {
        *due = Due {
            bytes: length.saturating_sub(message.len()),
            part: 1,
        };
    }
    let clean = message.get(length..).is_none_or(is_filler);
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
