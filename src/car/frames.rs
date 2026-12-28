//! Turns the lines of an adapter into whole messages. Headers are on, so every line is one CAN
//! frame: the sender's identifier and up to eight bytes. Long replies are put together here, for
//! each sender apart.

use super::command::digits;
use super::error::{ElmError, failure_line};
use super::remains::{PENDING, hex, refusals};
use super::reply::{FILLER, is_filler};
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};

/// How lines look on one connection.
#[derive(Clone, Default)]
pub(super) struct Shape {
    /// 29-bit identifiers were selected.
    pub extended: bool,
    /// The unit that is asked has an address byte.
    pub addressed: bool,
    /// Units with an address byte that the command has asked. What they send late may come at any time.
    pub known: BTreeSet<CanId>,
    /// What each unit was seen to fill each kind of frame with, up to eight bytes.
    filled: BTreeSet<(CanId, End, u8)>,
}

/// The frames in which a message can end. Many units treat them differently: they cut a message of one
/// frame to its length and fill the last frame of a long one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum End {
    /// The whole message is in one frame.
    Single,
    /// The last frame of a long message.
    Last,
}

/// Why a frame alone does not prove that its message is whole.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Doubt {
    /// It ends exactly where the message ends, and as filler ends. A frame that was filled, and lost as many
    /// bytes as it had filler, ends in the last digit of that, or it lost the filler only.
    Short,
    /// The same, and this unit was seen to fill such frames with that.
    Lost,
    /// It is filled with something that no unit fills with, or with more than one kind of byte. Two lines that
    /// ran together, with the middle of both lost, look like that.
    Uneven,
}

/// What a frame can carry.
const FRAME: usize = 8;

/// The address of a tester. A unit that is asked by an address byte puts it in front of every frame.
const TESTER: &[u8] = &[0xF1];

impl Shape {
    /// What stands in each frame of a unit before its message begins. It is the unit that puts it there, so it
    /// does not matter whether the adapter still uses the address itself.
    pub fn front(&self, from: Option<CanId>) -> &'static [u8] {
        let known = match from {
            Some(id) => self.known.contains(&id),
            None => !self.known.is_empty(),
        };
        match known || self.addressed && !from.is_some_and(CanId::is_obd_answer) {
            true => TESTER,
            false => &[],
        }
    }

    /// What to think of a frame without filler that ends in this byte.
    fn unfilled(&self, id: CanId, end: End, last: u8) -> Option<Doubt> {
        let alike = |filler: u8| filler & 0x0F == last & 0x0F;
        let seen =
            |(unit, kind, filler): &(CanId, End, u8)| (*unit, *kind) == (id, end) && alike(*filler);
        match self.filled.iter().any(seen) {
            true => Some(Doubt::Lost),
            false => FILLER.into_iter().any(alike).then_some(Doubt::Short),
        }
    }

    /// Whether a frame of this unit that ends so has lost what it was filled with, and perhaps more.
    pub fn lost(&self, id: Option<CanId>, end: End, last: u8) -> bool {
        id.is_some_and(|id| self.unfilled(id, end, last) == Some(Doubt::Lost))
    }
}

/// What the frames before a prompt say.
pub(super) struct Parsed {
    pub replies: Replies,
    /// Why they are not the whole reply: what the adapter said, or that a line is not a frame.
    pub failure: Option<ElmError>,
    /// Units with a frame that does not prove its message.
    pub doubts: BTreeMap<CanId, Doubt>,
    /// Units that are still at work, `None` for one whose name was lost. Noted from the lines themselves, so
    /// that nothing wrong with the rest of the reply can make one be forgotten.
    pub waiting: BTreeSet<Option<CanId>>,
}

pub(super) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// A line without the notice some adapters print while they look for the bus.
pub(super) fn unprefixed(line: &str) -> &str {
    line.strip_prefix("SEARCHING...").unwrap_or(line).trim()
}

/// A line split into the identifier it starts with and the rest. An adapter
/// shows a 29-bit identifier as four pairs or as one word of eight digits.
fn split_id(line: &str, extended: bool) -> (Option<CanId>, impl Iterator<Item = &str>) {
    let mut tokens = line.split_ascii_whitespace().peekable();
    let mut id = tokens.next().unwrap_or_default().to_owned();
    if extended && id.len() == 2 {
        for _ in 0..3 {
            match tokens.next_if(|t| t.len() == 2) {
                Some(pair) => id.push_str(pair),
                None => break,
            }
        }
    }
    let id = CanId::parse(&id).filter(|id| id.is_extended() == extended);
    (id, tokens)
}

/// Who sent a line, however damaged the rest of it is.
pub(super) fn sender(line: &str, extended: bool) -> Option<CanId> {
    split_id(unprefixed(line), extended).0
}

/// So many digits have the identifier, the length and the first byte of a message. No word of an adapter has
/// as many in a row: a name has a letter or a point between them, and a voltage has three.
const FRAME_DIGITS: usize = 7;

/// Whether something in a line, however damaged, is from a car and not a word of the adapter. The spaces of
/// a frame may be lost, and so may the line end between it and such a word.
pub(super) fn from_car(line: &str, extended: bool) -> bool {
    let line = unprefixed(line);
    let digits = |c: char| c.is_ascii_hexdigit() || c == ' ';
    let count = |part: &str| part.bytes().filter(u8::is_ascii_hexdigit).count();
    let bytes = line.contains(' ') && line.chars().all(digits);
    let mut parts = line.split(|c| !digits(c));
    sender(line, extended).is_some() || bytes || parts.any(|part| count(part) >= FRAME_DIGITS)
}

/// A line of an answer with headers off: the bytes of a reply to `service` with
/// no identifier before them, or a numbered part of a long one ("0: 49 02 01").
pub(super) fn headerless(line: &str, service: u8, shape: &Shape) -> bool {
    let line = unprefixed(line);
    // A lost space joins two bytes.
    let is_bytes =
        |word: &str| word.len().is_multiple_of(2) && word.bytes().all(|b| b.is_ascii_hexdigit());
    let answers = |line: &str| {
        let first = line.get(..2).and_then(byte);
        first.is_some_and(|b| b == service.wrapping_add(0x40) || b == 0x7F)
    };
    // Behind an address byte, and behind that and a length of one byte or two.
    let front = digits(shape.front(None));
    let hex = hex(line);
    let own = hex.strip_prefix(&front).filter(|_| !front.is_empty());
    let own = own.and_then(|own| match own.as_bytes().first() {
        Some(b'0') => own.get(2..),
        Some(b'1') => own.get(4..),
        _ => Some(own),
    });
    let answers = answers(line) || own.is_some_and(answers);
    line.starts_with("0:") || answers && line.split_ascii_whitespace().all(is_bytes)
}

/// Two hex digits.
pub(super) fn byte(token: &str) -> Option<u8> {
    let digits = token.len() == 2 && token.bytes().all(|b| b.is_ascii_hexdigit());
    u8::from_str_radix(token, 16).ok().filter(|_| digits)
}

/// One line with headers on: "7E8 06 41 00 BE 3F A8 13 00". Gives the bytes behind what stands in front of the
/// message.
pub(super) fn frame(line: &str, shape: &Shape) -> Result<(CanId, Vec<u8>), ElmError> {
    let (id, tokens) = split_id(line, shape.extended);
    let bytes: Option<Vec<u8>> = tokens.map(byte).collect();
    let bytes = bytes.ok_or(ElmError::Garbled)?;
    let id = id.filter(|_| (1..=FRAME).contains(&bytes.len()));
    let id = id.ok_or(ElmError::Garbled)?;
    let own = bytes.strip_prefix(shape.front(Some(id)));
    Ok((id, own.ok_or(ElmError::Unaddressed)?.to_vec()))
}

/// How many bytes a full frame has behind `front`.
pub(super) fn room_behind(front: &[u8]) -> usize {
    FRAME.saturating_sub(front.len())
}

/// How long a message is, as its first frame says.
pub(super) fn long_length(first: u8, second: u8) -> usize {
    usize::from(first & 0x0F) << 8 | usize::from(second)
}

/// A long reply being put together.
struct Long {
    length: usize,
    data: Vec<u8>,
    next: u8,
}

/// What one control unit has sent so far (ISO 15765-2).
#[derive(Default)]
struct Sender {
    messages: Vec<Vec<u8>>,
    long: Option<Long>,
    damaged: Option<ElmError>,
}

/// Whether a frame of `length` bytes, of which `used` carry the message, can be whole. A full one has `full`.
fn whole(length: usize, used: usize, full: usize) -> bool {
    length == full || length == used
}

/// Where a message ended, when it left room in its frame, and what stands in that room.
type Room = (End, Vec<u8>);

impl Sender {
    /// Takes one frame. A full one of this unit has `full` bytes: 8, or 7 behind an address byte.
    fn add(&mut self, frame: &[u8], full: usize) -> Result<Option<Room>, ElmError> {
        // Without the byte that says what kind of frame it is.
        let most = full.saturating_sub(1);
        let (&first, rest) = frame.split_first().ok_or(ElmError::Garbled)?;
        let low = usize::from(first & 0x0F);
        match first >> 4 {
            // A whole message in one frame: at most 7 bytes, then padding.
            0 if self.long.is_none() => {
                if !(1..=most).contains(&low) {
                    return Err(ElmError::Garbled);
                }
                let parts = rest.split_at_checked(low);
                let parts = parts.filter(|_| whole(frame.len(), 1 + low, full));
                let (data, room) = parts.ok_or(ElmError::Truncated)?;
                self.messages.push(data.to_vec());
                return Ok((low < most).then(|| (End::Single, room.to_vec())));
            }
            // The first frame of a long message holds its length and 6 bytes.
            1 if self.long.is_none() => {
                let (&second, data) = rest.split_first().ok_or(ElmError::Truncated)?;
                let length = long_length(first, second);
                if length < full {
                    return Err(ElmError::Garbled);
                }
                if frame.len() != full {
                    return Err(ElmError::Truncated);
                }
                self.long = Some(Long {
                    length,
                    data: data.to_vec(),
                    next: 1,
                });
            }
            // A following frame: numbered, 7 bytes unless it is the last.
            2 => {
                let long = self.long.as_mut().ok_or(ElmError::Truncated)?;
                let wanted = long.length.saturating_sub(long.data.len()).min(most);
                let used = wanted.saturating_add(1);
                let in_order = low == usize::from(long.next);
                let parts = rest.split_at_checked(wanted);
                let parts = parts.filter(|_| in_order && whole(frame.len(), used, full));
                let (data, room) = parts.ok_or(ElmError::Truncated)?;
                long.data.extend(data);
                long.next = long.next.wrapping_add(1) % 16;
                if long.data.len() == long.length {
                    self.messages.extend(self.long.take().map(|done| done.data));
                }
                return Ok((wanted < most).then(|| (End::Last, room.to_vec())));
            }
            0 | 1 => return Err(ElmError::Truncated),
            _ => return Err(ElmError::Garbled),
        }
        Ok(None)
    }

    fn finish(self) -> Result<Vec<Vec<u8>>, ElmError> {
        let damaged = self
            .damaged
            .or_else(|| self.long.map(|_| ElmError::Truncated));
        match damaged {
            // A damaged reply must not hide that the unit is still busy.
            Some(_) if self.messages.iter().any(|m| is_pending(m)) => Err(ElmError::Pending),
            Some(error) => Err(error),
            None => Ok(self.messages),
        }
    }
}

fn is_pending(message: &[u8]) -> bool {
    matches!(message, [0x7F, _, 0x78])
}

/// The messages of each control unit, by its CAN identifier.
pub type Replies = BTreeMap<CanId, Result<Vec<Vec<u8>>, ElmError>>;

/// Turns the text before the prompt into messages, when nothing is known about the units.
///
/// A line that is not a frame spoils the whole reply. A broken sequence spoils
/// the reply of its sender only, so that the others can still be read.
pub fn parse_reply(text: &str, extended: bool) -> Result<Replies, ElmError> {
    let mut shape = Shape {
        extended,
        ..Shape::default()
    };
    let mut parsed = parse(text, &mut shape);
    for id in parsed.doubts.into_keys() {
        parsed.replies.insert(id, Err(ElmError::Truncated));
    }
    match parsed.failure {
        Some(error) => Err(error),
        None => Ok(parsed.replies),
    }
}

/// The same for a connection that remembers how its units fill their frames.
pub(super) fn parse(text: &str, shape: &mut Shape) -> Parsed {
    let mut senders: BTreeMap<CanId, Sender> = BTreeMap::new();
    let mut doubts = BTreeMap::new();
    let mut failure = None;
    for line in lines(text) {
        // The search notice is progress only, and only ahead of the frames.
        let line = match senders.is_empty() {
            true => unprefixed(line),
            false => line,
        };
        if line.is_empty() {
            continue;
        }
        if let Some(error) = failure_line(line) {
            failure.get_or_insert(error);
            continue;
        }
        let (id, bytes) = match frame(line, shape) {
            Ok(frame) => frame,
            Err(error) => {
                // A line that is only damaged does not take back that one came without the address.
                let unaddressed = failure.take_if(|first| *first == ElmError::Unaddressed);
                failure = unaddressed.or(Some(error));
                continue;
            }
        };
        let sender = senders.entry(id).or_default();
        if sender.damaged.is_some() {
            continue;
        }
        let full = room_behind(shape.front(Some(id)));
        let (end, room) = match sender.add(&bytes, full) {
            Ok(Some(room)) => room,
            Ok(None) => continue,
            Err(e) => {
                sender.damaged = Some(e);
                continue;
            }
        };
        let doubt = match room.first() {
            None => bytes.last().and_then(|last| shape.unfilled(id, end, *last)),
            Some(filler) if is_filler(&room) => {
                shape.filled.insert((id, end, *filler));
                None
            }
            // Two lines that ran together. What stands before "please wait" does not settle it.
            Some(_) if !refusals(line, shape, PENDING).is_empty() => {
                sender.damaged = Some(ElmError::Truncated);
                continue;
            }
            Some(_) => Some(Doubt::Uneven),
        };
        if let Some(doubt) = doubt {
            let worst = doubts.entry(id).or_insert(doubt);
            *worst = doubt.max(*worst);
        }
    }
    let replies: Replies = senders
        .into_iter()
        .map(|(id, sender)| (id, sender.finish()))
        .collect();
    let waiting = refusals(text, shape, PENDING);
    let failure = match failure {
        // "Please wait" followed by silence is not the same as silence, and neither is an answer.
        Some(ElmError::NoData) if !waiting.is_empty() => Some(ElmError::Pending),
        Some(ElmError::NoData) if !replies.is_empty() => Some(ElmError::Truncated),
        None if replies.is_empty() => Some(ElmError::Empty),
        other => other,
    };
    Parsed {
        replies,
        failure,
        doubts,
        waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: u16, message: &[u8]) -> Result<Replies, ElmError> {
        Ok(Replies::from([(
            CanId::standard(id),
            Ok(vec![message.to_vec()]),
        )]))
    }

    #[test]
    fn single_frames_drop_their_padding() {
        let text = "7E8 04 41 0C 1A F8 00 00 00 \r\r";
        assert_eq!(
            parse_reply(text, false),
            one(0x7E8, &[0x41, 0x0C, 0x1A, 0xF8])
        );
    }

    #[test]
    fn a_29_bit_identifier_is_read_as_a_whole() {
        let id = CanId::parse("1F402E80").unwrap();
        let message = vec![vec![0x62, 0xF1, 0x20, 0x41]];
        for text in [
            "1F 40 2E 80 04 62 F1 20 41 00 00 00\r",
            "1F402E80 04 62 F1 20 41 00 00 00\r",
        ] {
            let replies = parse_reply(text, true).unwrap();
            assert_eq!(
                replies,
                Replies::from([(id, Ok(message.clone()))]),
                "{text:?}"
            );
        }
        for text in [
            "752 01 62\r",
            "1F 40 2E 8 04 62 F1 20 41\r",
            "20 40 2E 80 01 62\r",
        ] {
            assert_eq!(parse_reply(text, true), Err(ElmError::Garbled), "{text:?}");
        }
        let waiting = |extended| {
            let shape = Shape {
                extended,
                ..Shape::default()
            };
            refusals("1F 40 2E 80 03 7F 22 78", &shape, PENDING)
        };
        assert_eq!(waiting(true), [Some(id)].into());
        assert!(!waiting(false).contains(&Some(id)));
    }

    #[test]
    fn a_search_notice_before_the_frames_is_progress_only() {
        let message = [0x41, 0x0C, 0x1A, 0xF8];
        for text in [
            "SEARCHING...\r7E8 04 41 0C 1A F8 00 00 00\r",
            "SEARCHING...7E8 04 41 0C 1A F8 00 00 00\r",
        ] {
            assert_eq!(parse_reply(text, false), one(0x7E8, &message), "{text:?}");
        }
        for text in [
            "7E8 04 41 0C 1A F8 00 00 00\rSEARCHING...\r",
            "SEARCHING\r7E8 02 43 00 00 00 00 00 00\r",
        ] {
            assert_eq!(parse_reply(text, false), Err(ElmError::Garbled), "{text:?}");
        }
    }

    #[test]
    fn long_reply_is_joined_and_padding_dropped() {
        let text = "652 10 0A 62 F1 8C 41 42 43\r652 21 44 45 46 47 00 00 00\r";
        let message = [0x62, 0xF1, 0x8C, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47];
        assert_eq!(parse_reply(text, false), one(0x652, &message));
    }

    #[test]
    fn frame_numbers_wrap_after_f() {
        let mut text = String::from("652 10 84 00 00 00 00 00 00\r");
        for i in 1..=18 {
            text.push_str(&format!("652 2{:X} 01 01 01 01 01 01 01\r", i % 16));
        }
        let message = parse_reply(&text, false)
            .unwrap()
            .remove(&CanId::standard(0x652))
            .unwrap()
            .unwrap();
        assert_eq!(message[0].len(), 132);
    }

    #[test]
    fn replies_of_two_units_may_be_interleaved() {
        let text = "7E8 10 08 43 03 01 71 03 00\r7E9 10 08 43 03 04 20 01 43\r\
                    7E9 21 03 00 00 00 00 00 00\r7E8 21 04 20 00 00 00 00 00\r";
        let replies = parse_reply(text, false).unwrap();
        assert_eq!(
            replies[&CanId::standard(0x7E8)],
            Ok(vec![vec![0x43, 3, 1, 0x71, 3, 0, 4, 0x20]])
        );
        assert_eq!(
            replies[&CanId::standard(0x7E9)],
            Ok(vec![vec![0x43, 3, 4, 0x20, 1, 0x43, 3, 0]])
        );
    }

    #[test]
    fn every_adapter_failure_is_a_distinct_error() {
        let cases = [
            ("NO DATA\r", ElmError::NoData),
            ("UNABLE TO CONNECT\r", ElmError::UnableToConnect),
            ("CAN ERROR\r", ElmError::CanError),
            ("STOPPED\r", ElmError::Stopped),
            ("?\r", ElmError::UnknownCommand),
            ("BUFFER FULL\r", ElmError::BufferFull),
            ("7E8 04 41 0C 1A F8\rBUFFER FULL\r", ElmError::BufferFull),
            (
                "7E8 04 41 0C 1A <DATA ERROR\r",
                ElmError::Adapter("DATA ERROR"),
            ),
            ("BUS BUSY\r", ElmError::Adapter("BUS BUSY")),
            ("LV RESET\r", ElmError::Adapter("LV RESET")),
            ("ERR94\r", ElmError::Adapter("ERR")),
            ("ELM327 v1.5\r", ElmError::AdapterReset),
            ("", ElmError::Empty),
            ("\r\r", ElmError::Empty),
            ("7E8 04 41 0C 1A F\r", ElmError::Garbled),
            ("41 0C 1A F8\r", ElmError::Garbled),
            ("7E8\r", ElmError::Garbled),
            ("7E8 03 7F 22 78\rNO DATA\r", ElmError::Pending),
        ];
        for (text, error) in cases {
            assert_eq!(parse_reply(text, false), Err(error), "{text:?}");
        }
    }

    /// With an address byte the tester's F1 stands in front of every frame and is no part of the
    /// message, so each frame holds one byte less.
    #[test]
    fn behind_an_address_every_frame_holds_one_byte_less() {
        let shape = Shape {
            addressed: true,
            ..Shape::default()
        };
        let read = |text: &str| {
            let mut parsed = parse(text, &mut shape.clone());
            let reply = parsed.replies.remove(&CanId::standard(0x612));
            match parsed.failure {
                Some(error) => Err(error),
                None => reply.unwrap_or(Err(ElmError::NoData)),
            }
        };
        let six = vec![vec![0x62, 1, 2, 3, 4, 5]];
        assert_eq!(read("612 F1 06 62 01 02 03 04 05\r"), Ok(six));
        assert_eq!(read("612 F1 02 50 03\r"), Ok(vec![vec![0x50, 0x03]]));
        let long = vec![vec![0x62, 1, 2, 3, 4, 5, 6]];
        assert_eq!(
            read("612 F1 10 07 62 01 02 03 04\r612 F1 21 05 06\r"),
            Ok(long)
        );
        let mut text = String::from("612 F1 10 6E 00 00 00 00 00\r");
        for i in 1..=18 {
            text.push_str(&format!("612 F1 2{:X} 01 01 01 01 01 01\r", i % 16));
        }
        assert_eq!(read(&text).unwrap()[0].len(), 110);
        for (text, error) in [
            ("612 F1\r", ElmError::Garbled),
            ("612 F1 07 62 01 02 03 04 05\r", ElmError::Garbled),
            ("612 F1 10 06 62 01 02 03 04\r", ElmError::Garbled),
            ("612 F1 10 0A 62 01 02 03\r", ElmError::Truncated),
            ("612 F1 21 05 06 00 00 00 00\r", ElmError::Truncated),
            // nine bytes, which no frame has
            ("612 F1 06 62 01 02 03 04 05 06\r", ElmError::Garbled),
            ("612 02 50 03\r", ElmError::Unaddressed),
            ("612 06 62 01 02 03 04 05 00\r", ElmError::Unaddressed),
            // The other frames do not hide it, and nor does damage.
            ("612 F1 02 50 03\r612 02 50 03\r", ElmError::Unaddressed),
            ("612 02 50 03\r612 F1 02 5\r", ElmError::Unaddressed),
        ] {
            assert_eq!(read(text), Err(error), "{text:?}");
        }
        // The engine unit answers a standard question in between without it.
        let mut both = shape.clone();
        let replies = parse("7E8 04 41 0C 1A F8 00 00 00\r", &mut both).replies;
        let engine = &replies[&CanId::standard(0x7E8)];
        assert_eq!(*engine, Ok(vec![vec![0x41, 0x0C, 0x1A, 0xF8]]));

        let unit = Some(CanId::standard(0x612));
        let waiting = |text| refusals(text, &shape, PENDING);
        assert_eq!(waiting("612 F1 03 7F 22 78 00 00 00"), [unit].into());
        assert_eq!(waiting("612F1037F2278"), [unit].into());
        let data = "612 F1 10 08 62 F1 50 11 7F\r612 F1 21 78 22 78 00 00 00";
        assert_eq!(waiting(data), [].into());
    }

    #[test]
    fn a_broken_sequence_spoils_only_its_sender() {
        use ElmError::{Garbled, Truncated};
        let cases = [
            // the second frame never arrived
            ("7E9 10 0A 62 F1 8C 41 42 43\r", Truncated),
            // a frame is missing in the middle
            (
                "7E9 10 14 62 F1 8C 41 42 43\r7E9 22 44 45 46 47 48 49 4A\r",
                Truncated,
            ),
            // the first frame was lost
            ("7E9 21 44 45 46 47 00 00 00\r", Truncated),
            // a following frame that is too short
            ("7E9 10 14 62 F1 8C 41 42 43\r7E9 21 44 45\r", Truncated),
            // a new message before the long one ended
            ("7E9 10 0A 62 F1 8C 41 42 43\r7E9 02 41 00\r", Truncated),
            // lengths that the two kinds of frame cannot have
            ("7E9 10 02 43 00 01 71 03 00\r", Garbled),
            ("7E9 08 43 00 00 00 00 00 00\r", Garbled),
            ("7E9 00 43\r", Garbled),
            ("7E9 05 43 00\r", Truncated),
        ];
        for (text, error) in cases {
            let replies =
                parse_reply(&format!("7E8 02 43 00 00 00 00 00 00\r{text}"), false).unwrap();
            assert_eq!(
                replies[&CanId::standard(0x7E8)],
                Ok(vec![vec![0x43, 0x00]]),
                "{text:?}"
            );
            assert_eq!(replies[&CanId::standard(0x7E9)], Err(error), "{text:?}");
        }
    }
}
