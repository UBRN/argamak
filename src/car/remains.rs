//! What can still be made out in text that is not believed. Spaces, line ends and bytes get lost on the way,
//! so the digits count here and not the words. Nothing of this is ever taken for an answer.

use super::command::digits;
use super::error::failure_line;
use super::frames::{End, Shape, byte, frame, lines, long_length, room_behind, unprefixed};
use super::reply::{BUSY, FILLER, is_filler};
use crate::knowledge::CanId;
use std::collections::BTreeSet;

/// How the answers to the requests of this program begin.
const ANSWERS: [u8; 11] = [
    0x41, 0x42, 0x43, 0x46, 0x47, 0x49, 0x4A, 0x50, 0x59, 0x62, 0x7F,
];

/// The reason of a refusal that is none: the unit is still at work, and its answer comes later.
pub(super) const PENDING: u8 = 0x78;

/// What can be seen of one message.
#[derive(Clone, Debug, Default)]
pub(super) struct Remains {
    /// Who sent it, where that came whole.
    pub from: Option<CanId>,
    /// Its bytes up to the damage. Empty where nothing can be made out.
    pub message: Vec<u8>,
    /// How many of them are known to stand in their place.
    pub sure: usize,
    /// Whether nothing of it is missing.
    pub whole: bool,
    /// Its lines without spaces. None when it is whole.
    lines: Vec<String>,
    /// What stands in each of them before the message.
    front: &'static [u8],
    /// The number of the part that comes next, and how many bytes are still to come.
    due: Option<(u8, usize)>,
}

/// One frame, as far as it can be read.
struct Frame {
    /// Behind what stands in front of the message, up to the damage, and never more than `room`.
    bytes: Vec<u8>,
    /// How many of them a full one has.
    room: usize,
    /// Each of them is a word of its own, behind an identifier.
    clean: bool,
    /// It is as long as eight bytes, so nothing of it is lost.
    full: bool,
}

impl Frame {
    fn new(words: &[&str], clean: bool, front: &[u8]) -> Frame {
        let mut bytes = Vec::new();
        for word in words {
            let hex = word.bytes().all(|b| b.is_ascii_hexdigit());
            // Nobody knows which digit is missing.
            if hex && !word.len().is_multiple_of(2) {
                break;
            }
            let pairs = word.as_bytes().chunks(2);
            bytes.extend(pairs.map_while(|pair| byte(std::str::from_utf8(pair).ok()?)));
            if !hex {
                break;
            }
        }
        bytes.truncate(room_behind(&[]));
        // Where that is missing, the frame is read like one of any other unit.
        let own = bytes.strip_prefix(front);
        let front = if own.is_some() { front } else { &[] };
        let (bytes, room) = (own.unwrap_or(&bytes).to_vec(), room_behind(front));
        let digits: usize = words.iter().map(|word| word.len()).sum();
        let full = digits == 16;
        Frame {
            bytes,
            room,
            clean,
            full,
        }
    }
}

impl Remains {
    /// What a frame begins with: a message, or a part of one of which the beginning is not there.
    fn begin(frame: &Frame) -> Remains {
        let is = |message: &[u8]| Remains {
            message: message.to_vec(),
            sure: message.len(),
            ..Remains::default()
        };
        match &frame.bytes[..] {
            [length @ 1..=7, rest @ ..] => {
                let mut one = Remains::default();
                let filled = one.take(rest, usize::from(*length), frame);
                // The length may be that of another frame.
                if filled { one } else { is(rest) }
            }
            [first @ 0x10..=0x1F, second, rest @ ..] => {
                let left = long_length(*first, *second).checked_sub(rest.len());
                let all = frame.full && frame.bytes.len() == frame.room;
                let left = left.filter(|left| all && *left > 0);
                Remains {
                    due: left.map(|left| (1, left)),
                    ..is(rest)
                }
            }
            [0x20..=0x2F, ..] => is(&[]),
            // No message is so long, and none begins like that.
            [0 | 8..=0x0F, rest @ ..] => is(rest),
            // The length is lost.
            all => is(all),
        }
    }

    /// Takes the next part of a long message.
    fn go_on(&mut self, frame: &Frame) {
        let Some((number, left)) = self.due.take() else {
            return;
        };
        let used = left.min(frame.room.saturating_sub(1));
        self.take(frame.bytes.get(1..).unwrap_or_default(), used, frame);
        let rest = left.saturating_sub(used);
        // A lost space takes no digit away.
        if frame.full && frame.bytes.len() == frame.room && rest > 0 {
            self.whole = false;
            self.due = Some((number.wrapping_add(1) % 16, rest));
        }
    }

    /// Takes the data of a frame, of which `used` bytes belong to the message, and says whether there is nothing
    /// but filler behind them. It is whole if this frame ends it.
    fn take(&mut self, data: &[u8], used: usize, frame: &Frame) -> bool {
        let (data, room) = data.split_at_checked(used).unwrap_or((data, &[]));
        self.message.extend(data);
        let filled = is_filler(room);
        let all = data.len() == used;
        self.whole = frame.clean && filled && all && (frame.full || room.is_empty());
        // A frame that lost bytes of the message has as many bytes of filler in their place.
        let moved = !frame.full && !room.is_empty() && data.last() == room.first();
        if !moved {
            self.sure = self.message.len();
        }
        filled
    }

    /// Judges it by its last frame: one that ends with the message may have lost its filler, and more.
    fn end(&mut self, frame: &Frame, end: End, shape: &Shape) {
        let lost = |last: &u8| !frame.full && shape.lost(self.from, end, *last);
        if self.whole && frame.bytes.last().is_some_and(lost) {
            self.whole = false;
            let before = self.message.len().saturating_add(1);
            self.sure = before.saturating_sub(frame.bytes.len());
        }
        if self.whole {
            self.lines.clear();
        }
    }

    /// Whether it may be what is left of this message of this unit, where one run of characters was lost or
    /// spoiled. A unit that refused or asked for time said so before.
    pub fn may_be_left_of(&self, unit: CanId, message: &[u8]) -> bool {
        let Some(service) = message.first().map(|first| first.wrapping_sub(0x40)) else {
            return false;
        };
        let refused = match self.message[..] {
            [0x7F, _, reason, ..] => reason,
            _ => BUSY,
        };
        let left_with = |filler: Option<u8>| {
            let written = |message: &[u8]| written(unit, self.front, message, filler);
            let mut frames = written(&[0x7F, service, refused]);
            frames.extend(written(&[0x7F, service, PENDING]));
            frames.extend(written(message));
            let is_left = |line: &String| {
                let mut starts = 0..frames.len();
                starts.any(|at| frames.get(at..).is_some_and(|text| is_left_of(line, text)))
            };
            self.lines.iter().all(is_left)
        };
        let fillers = FILLER.into_iter().map(Some).chain([None]);
        !self.lines.is_empty() && fillers.into_iter().any(left_with)
    }
}

/// The lines in which a unit gives this message behind `front`, without spaces.
fn written(unit: CanId, front: &[u8], message: &[u8], filler: Option<u8>) -> Vec<String> {
    let frame = |start: &[u8], data: &[u8]| {
        let mut bytes = [front, start, data].concat();
        if let Some(filler) = filler {
            bytes.resize(8, filler);
        }
        format!("{unit}{}", digits(&bytes))
    };
    let [high, low] = u16::try_from(message.len())
        .unwrap_or_default()
        .to_be_bytes();
    // Without the byte that says what kind of frame it is.
    let most = room_behind(front).saturating_sub(1);
    match message.split_at_checked(most.saturating_sub(1)) {
        Some((first, rest)) if message.len() > most => {
            let numbers = (1..=15).chain([0]).cycle();
            let parts = rest.chunks(most).zip(numbers);
            let parts = parts.map(|(part, number)| frame(&[0x20 | number], part));
            [frame(&[0x10 | high, low], first)]
                .into_iter()
                .chain(parts)
                .collect()
        }
        _ => vec![frame(&[low], message)],
    }
}

/// Whether a line is how these lines begin, and then either ends or goes on after one gap to the end of one
/// of them.
fn is_left_of(line: &str, frames: &[String]) -> bool {
    let mut text = String::new();
    let mut ends = Vec::new();
    for frame in frames {
        text.push_str(frame);
        ends.push(text.len());
    }
    let same = line.bytes().zip(text.bytes());
    let same = same.take_while(|(one, other)| one == other).count();
    let rest = line.get(same..).unwrap_or(line);
    let rest = rest.trim_start_matches(|c: char| !c.is_ascii_hexdigit());
    let goes_on = |end: &usize| {
        text.get(same..*end)
            .is_some_and(|text| text.ends_with(rest))
    };
    rest.is_empty() || ends.iter().any(goes_on)
}

/// A line without the identifier that it starts with.
struct Read<'a> {
    from: Option<CanId>,
    words: Vec<&'a str>,
    /// How many of the words may still be a piece of an identifier that was damaged.
    pieces: usize,
}

impl Read<'_> {
    /// Every way in which the words can be a frame.
    fn starts(&self) -> impl Iterator<Item = &[&str]> {
        (0..=self.pieces).filter_map(|at| self.words.get(at..))
    }
}

/// Without spaces an identifier has this many digits.
fn id_digits(extended: bool) -> usize {
    if extended { 8 } else { 3 }
}

fn read<'a>(line: &'a str, shape: &Shape) -> Read<'a> {
    let extended = shape.extended;
    let line = unprefixed(line);
    // An adapter that lost its settings numbers the parts of a long answer: "0: 49 02 01".
    let line = match line.split_once(':') {
        Some((number, part)) if number.len() == 1 => part,
        _ => line,
    };
    let words = || line.split_ascii_whitespace();
    let mut id = String::new();
    let mut behind = Vec::new();
    for word in words() {
        let missing = id_digits(extended).saturating_sub(id.len());
        let (own, rest) = word.split_at_checked(missing).unwrap_or((word, ""));
        id.push_str(own);
        behind.extend((!rest.is_empty()).then_some(rest));
    }
    // A byte has two digits, so the word with a short identifier has an odd number of them. In the same word
    // only the beginning of a frame can go on.
    let first = words().next().unwrap_or_default().len();
    let odd = !first.is_multiple_of(2);
    let starts = if extended { !odd } else { odd && first >= 3 };
    let joined = first > id_digits(extended);
    let from = CanId::parse(&id);
    let kinds: &[char] = match shape.front(from) {
        [] => &['0', '1', '2'],
        _ => &['F', 'f'],
    };
    let fits = |frame: &&str| !joined || frame.starts_with(kinds);
    let fits = starts && behind.first().is_none_or(fits);
    match from.filter(|_| fits) {
        Some(from) => Read {
            from: Some(from),
            words: behind,
            pieces: 0,
        },
        None => Read {
            from: None,
            words: words().skip(usize::from(odd)).collect(),
            pieces: id_digits(extended) / 2,
        },
    }
}

/// Every message in a text, as far as it can be seen. A line that shows nothing gives an empty one.
pub(super) fn remains(text: &str, shape: &Shape) -> Vec<Remains> {
    let text = lines_apart(text, shape);
    let of_adapter = |line: &&str| {
        line.is_empty()
            || line.eq_ignore_ascii_case("OK")
            || line.starts_with("AT")
            || failure_line(line).is_some()
    };
    let mut found: Vec<Remains> = Vec::new();
    for line in lines(&text)
        .map(unprefixed)
        .filter(|line| !of_adapter(line))
    {
        let clean = frame(line, shape).is_ok();
        let seen = read(line, shape);
        let shown = line.split_ascii_whitespace().collect::<String>();
        let shown = shown.to_ascii_uppercase();
        let front = shape.front(seen.from);
        let whole = Frame::new(&seen.words, clean, front);
        // A long message goes on.
        if let [part @ 0x20..=0x2F, ..] = &whole.bytes[..]
            && let Some(long) = found.iter_mut().rfind(|one| {
                one.from == seen.from && one.due.is_some_and(|(next, _)| next == part & 0x0F)
            })
        {
            long.go_on(&whole);
            long.lines.push(shown);
            long.end(&whole, End::Last, shape);
            continue;
        }
        let one = |words: &[&str]| {
            let frame = Frame::new(words, clean, front);
            let mut one = Remains {
                from: seen.from,
                front,
                lines: vec![shown.clone()],
                ..Remains::begin(&frame)
            };
            one.end(&frame, End::Single, shape);
            one
        };
        // Without its sender a line shows something only where a message begins as answers do.
        let is_answer =
            |one: &Remains| matches!(&one.message[..], [first, _, ..] if ANSWERS.contains(first));
        let before = found.len();
        let all = seen.starts().map(one);
        found.extend(all.filter(|one| one.from.is_some() || is_answer(one)));
        if found.len() == before {
            found.push(Remains {
                front,
                lines: vec![shown],
                ..Remains::default()
            });
        }
    }
    found
}

/// The hex digits of a text, whatever stands between them.
pub(super) fn hex(text: &str) -> String {
    let digits = text.chars().filter(char::is_ascii_hexdigit);
    digits.map(|digit| digit.to_ascii_uppercase()).collect()
}

/// The message of a frame that shows no damage, empty for a part of a long one. `begun` tells whether the
/// beginning of one came before it, and `room` how many bytes a full frame has.
fn undamaged(bytes: &[u8], room: usize, begun: bool) -> Option<&[u8]> {
    match bytes {
        [length @ 1..=7, rest @ ..] => {
            let (message, room) = rest.split_at_checked(usize::from(*length))?;
            is_filler(room).then_some(message)
        }
        [0x10..=0x1F, ..] if bytes.len() == room => Some(&[]),
        [0x20..=0x2F, ..] if begun => Some(&[]),
        _ => None,
    }
}

/// Who refuses with this reason in a text; `None` for a unit whose name was lost. Of a damaged line it is
/// enough that it may say so anywhere, since its length, its name and the line end before it may be what was
/// lost: a unit that is still at work would answer on top of the next request.
pub(super) fn refusals(text: &str, shape: &Shape, code: u8) -> BTreeSet<Option<CanId>> {
    // Every piece of a reply is looked at, and most have none.
    if !hex(text).contains("7F") {
        return BTreeSet::new();
    }
    let wanted = format!("{code:02X}");
    let mut begun = BTreeSet::new();
    let who = |line: &str| {
        let whole = frame(line, shape).ok();
        let whole = whole.as_ref().and_then(|(id, bytes)| {
            if matches!(bytes[..], [0x10..=0x1F, ..]) {
                begun.insert(*id);
            }
            let room = room_behind(shape.front(Some(*id)));
            undamaged(bytes, room, begun.contains(id))
        });
        let says = match whole {
            Some(message) => {
                let reason = message.strip_prefix(&[0x7F]).unwrap_or_default();
                reason.iter().take(2).any(|byte| *byte == code)
            }
            None => {
                let digits = hex(line);
                // The service between them may be lost too.
                let mut behind = digits.split("7F").skip(1);
                let near = |rest: &str| rest.get(..4).unwrap_or(rest).contains(&wanted);
                behind.any(near)
            }
        };
        says.then(|| read(line, shape).from)
    };
    let text = lines_apart(text, shape);
    lines(&text).map(unprefixed).filter_map(who).collect()
}

/// The same text with two frames apart that a lost line end joined: "... 00 007E8 04 43 ...". Only for
/// identifiers that can stand there, since a byte that lost its space looks like one.
fn lines_apart(text: &str, shape: &Shape) -> String {
    let extended = shape.extended;
    let mut apart = String::new();
    for line in lines(text) {
        if frame(line, shape).is_ok() {
            apart.extend([line, "\r"]);
            continue;
        }
        let own = read(line, shape).from;
        let known =
            |id: &str| CanId::parse(id).is_some_and(|id| Some(id) == own || id.is_obd_answer());
        let words: Vec<&str> = line.split(' ').collect();
        // With so many digits it is more than one frame, wherever the next one begins.
        let digits: usize = words.iter().map(|word| word.len()).sum();
        let is_long = digits > id_digits(extended).saturating_add(16);
        for (at, word) in words.iter().enumerate() {
            // An identifier in one word, or in pairs of which this word ends with the first.
            let in_one = word.len().checked_sub(id_digits(extended));
            let in_pairs = word.len().checked_sub(2).filter(|_| extended);
            let next = at.saturating_add(1)..at.saturating_add(4);
            let next = words.get(next).unwrap_or_default();
            let starts = |from: &usize, next: &[&str]| {
                let id = word.get(*from..).unwrap_or_default();
                let after_bytes = from.is_multiple_of(2) || is_long;
                at > 0 && after_bytes && known(&[&[id][..], next].concat().concat())
            };
            let start = in_one.filter(|from| starts(from, &[]));
            let start = start.or_else(|| in_pairs.filter(|from| starts(from, next)));
            let (before, id) = word
                .split_at_checked(start.unwrap_or_default())
                .unwrap_or(("", word));
            apart.push_str(before);
            if start.is_some() {
                apart.push('\r');
            }
            apart.push_str(id);
            apart.push(' ');
        }
        apart.push('\r');
    }
    apart
}
