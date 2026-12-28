//! A second reading of the same frames, written from ISO 15765-2 and ISO 14229 alone. It shares nothing with
//! the program, so that the two can be held against each other.

use super::data::Frame;
use argamak::knowledge::CanId;
use std::collections::BTreeMap;

/// What one unit sent: whole messages, or why its frames do not make any.
pub type Sent = Result<Vec<Vec<u8>>, &'static str>;

#[derive(Default)]
struct Open {
    length: usize,
    data: Vec<u8>,
    next: u8,
}

/// The messages of each sender. In the frames of the one with an address byte the tester's F1 comes first.
pub fn messages(frames: &[Frame], addressed: Option<CanId>) -> BTreeMap<CanId, Sent> {
    let mut senders: BTreeMap<CanId, (Sent, Option<Open>)> = BTreeMap::new();
    for frame in frames {
        let (done, open) = senders.entry(frame.id).or_insert((Ok(Vec::new()), None));
        let data = match addressed == Some(frame.id) {
            true => frame.data.strip_prefix(&[0xF1]).ok_or("not for F1"),
            false => Ok(&frame.data[..]),
        };
        // Of the eight bytes, the address takes one.
        let room = if addressed == Some(frame.id) { 7 } else { 8 };
        if let Ok(whole) = done
            && let Err(why) = data.and_then(|data| take(data, room, open, whole))
        {
            *done = Err(why);
        }
    }
    let finished = senders.into_iter().map(|(id, (done, open))| match open {
        Some(_) => (id, done.and(Err("last frames missing"))),
        None => (id, done),
    });
    finished.collect()
}

fn take(
    data: &[u8],
    room: usize,
    open: &mut Option<Open>,
    whole: &mut Vec<Vec<u8>>,
) -> Result<(), &'static str> {
    let (&first, rest) = data.split_first().ok_or("empty frame")?;
    let low = usize::from(first & 0x0F);
    match first >> 4 {
        0 => {
            if open.is_some() || low == 0 || low >= room || rest.len() < low {
                return Err("bad single frame");
            }
            whole.push(rest[..low].to_vec());
        }
        1 => {
            let (&second, start) = rest.split_first().ok_or("bad first frame")?;
            let length = low << 8 | usize::from(second);
            if open.is_some() || length < room || data.len() != room {
                return Err("bad first frame");
            }
            *open = Some(Open {
                length,
                data: start.to_vec(),
                next: 1,
            });
        }
        2 => {
            let long = open.as_mut().ok_or("no first frame")?;
            let used = (long.length - long.data.len()).min(room - 1);
            if low != usize::from(long.next) {
                return Err("frame out of order");
            }
            if rest.len() < used {
                return Err("short following frame");
            }
            long.data.extend(&rest[..used]);
            long.next = (long.next + 1) % 16;
            if long.data.len() == long.length {
                whole.extend(open.take().map(|done| done.data));
            }
        }
        // flow control carries no data
        3 => {}
        _ => return Err("unknown kind of frame"),
    }
    Ok(())
}

/// What the messages of one unit say to one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Positive(Vec<u8>),
    Negative(u8),
    /// "Please wait" and nothing after it.
    Pending,
    /// A message for another request, more than one final answer, or an answer behind "busy".
    Misfit,
    Nothing,
}

/// How many bytes after the service a positive answer repeats.
fn repeated(service: u8) -> usize {
    match service {
        0x02 | 0x22 => 2,
        0x01 | 0x06 | 0x09 | 0x10 | 0x19 => 1,
        _ => 0,
    }
}

pub fn answer(request: &[u8], messages: &[Vec<u8>]) -> Answer {
    let service = request[0];
    let echo = request.get(1..=repeated(service)).unwrap_or_default();
    let (mut found, mut last) = (None, Answer::Nothing);
    for message in messages {
        let this = match message[..] {
            [0x7F, about, 0x78] if about == service && found.is_none() => {
                last = Answer::Pending;
                continue;
            }
            [0x7F, about, code] if about == service => Answer::Negative(code),
            [first, ref rest @ ..]
                if first == service.wrapping_add(0x40)
                    && rest.starts_with(echo)
                    && (rest.len() > echo.len() || service == 0x10) =>
            {
                Answer::Positive(message.clone())
            }
            _ => return Answer::Misfit,
        };
        if found.replace(this).is_some() {
            return Answer::Misfit;
        }
    }
    found.unwrap_or(last)
}

/// The codes in a list, those of a module with their state. `None` when this is no list, or not a whole one.
pub fn codes(message: &[u8]) -> Option<Vec<String>> {
    let (list, size, count) = match message {
        [0x59, 0x02, _, list @ ..] => (list, 4, None),
        [0x43 | 0x47 | 0x4A, count, list @ ..] => (list, 2, Some(usize::from(*count))),
        _ => return None,
    };
    let entries = list.chunks_exact(size);
    let whole = entries.remainder().is_empty() && count.is_none_or(|count| count == entries.len());
    let entry = |entry: &[u8]| {
        let letter = ['P', 'C', 'B', 'U'][usize::from(entry[0] >> 6)];
        let code = format!("{letter}{:02X}{:02X}", entry[0] & 0x3F, entry[1]);
        match entry[2..] {
            [kind, state] => format!("{code}-{kind:02X} {state:02X}"),
            _ => code,
        }
    };
    whole.then(|| entries.map(entry).collect())
}
