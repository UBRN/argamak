//! ELM327: reply parser and adapter session.
//!
//! Headers are on, so every line is one CAN frame: the sender's identifier and
//! up to eight bytes. Long replies are put together here, for each sender apart.

use crate::guard::Request;
use crate::obd::{BUSY, match_reply};
use crate::transport::{AtCommand, CanId, Command, Source, Transport};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ElmError {
    #[error("no answer from the car (NO DATA)")]
    NoData,
    #[error("the adapter could not connect to the car (UNABLE TO CONNECT)")]
    UnableToConnect,
    #[error("CAN bus error")]
    CanError,
    #[error("the adapter was interrupted (STOPPED)")]
    Stopped,
    #[error("the adapter did not understand the command (?)")]
    UnknownCommand,
    #[error("the reply was too long for the adapter (BUFFER FULL)")]
    BufferFull,
    #[error("adapter reported {0}")]
    Adapter(&'static str),
    #[error("the adapter restarted by itself")]
    AdapterReset,
    #[error("the adapter sent data that nothing asked for")]
    Unexpected,
    #[error("the reply was cut off or had missing frames")]
    Truncated,
    #[error("unreadable reply from the adapter")]
    Garbled,
    #[error("the reply was empty")]
    Empty,
    #[error("the module refused: {}", crate::obd::refusal(*.0))]
    Negative(u8),
    #[error("the module asked for more time and no final answer arrived")]
    Pending,
    #[error("the reply does not belong to the request; another tool may be talking to the car")]
    Mismatch,
    #[error("the adapter did not finish its reply in time")]
    Timeout,
    #[error("not sent: the state of the connection is uncertain")]
    Dead,
    #[error("lost the connection to the adapter: {0}")]
    Connection(String),
    #[error("the adapter does not support the command it was given ({0})")]
    Unsupported(String),
    #[error(
        "the adapter did not identify itself as an ELM327, so it is not trusted; the car is not \
         the cause"
    )]
    NotElm327,
    #[error(
        "no readable answer to the reset; a USB adapter may use another serial speed than the \
         usual 38400, such as 115200"
    )]
    NoAdapter,
}

impl ElmError {
    /// Errors after which nothing more is sent on this connection, because the
    /// state of the adapter or of the request is not known.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            ElmError::UnableToConnect
                | ElmError::CanError
                | ElmError::Stopped
                | ElmError::UnknownCommand
                | ElmError::Adapter(_)
                | ElmError::AdapterReset
                | ElmError::Unexpected
                | ElmError::Mismatch
                | ElmError::Empty
                | ElmError::Pending
                | ElmError::Timeout
                | ElmError::Dead
                | ElmError::Connection(_)
                | ElmError::Unsupported(_)
                | ElmError::NotElm327
                | ElmError::NoAdapter
        )
    }
}

/// Fixed words an adapter prints when something went wrong. The line itself is
/// never put in an error: it can carry data bytes from the car.
const ADAPTER_FAILURES: [&str; 8] = [
    "BUS BUSY",
    "BUS ERROR",
    "DATA ERROR",
    "RX ERROR",
    "FB ERROR",
    "LV RESET",
    "ACT ALERT",
    "LP ALERT",
];

fn failure_line(line: &str) -> Option<ElmError> {
    if line == "?" {
        Some(ElmError::UnknownCommand)
    } else if line.contains("ELM327") {
        Some(ElmError::AdapterReset)
    } else if line.contains("NO DATA") {
        Some(ElmError::NoData)
    } else if line.contains("UNABLE TO CONNECT") {
        Some(ElmError::UnableToConnect)
    } else if line.contains("CAN ERROR") {
        Some(ElmError::CanError)
    } else if line.contains("STOPPED") {
        Some(ElmError::Stopped)
    } else if line.contains("BUFFER FULL") {
        Some(ElmError::BufferFull)
    } else if line.starts_with("ERR") {
        Some(ElmError::Adapter("ERR"))
    } else {
        ADAPTER_FAILURES
            .iter()
            .find(|word| line.contains(*word))
            .map(|word| ElmError::Adapter(word))
    }
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// A line without the notice some adapters print while they look for the bus.
fn unprefixed(line: &str) -> &str {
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
fn sender(line: &str, extended: bool) -> Option<CanId> {
    split_id(unprefixed(line), extended).0
}

/// Who says "response pending" in a line, if anyone does.
fn pending_from(line: &str, extended: bool) -> Option<CanId> {
    let (id, rest) = split_id(unprefixed(line), extended);
    let start: Vec<&str> = rest.take(4).collect();
    id.filter(|_| matches!(start[..], ["03", "7F", _, "78"]))
}

/// A line of an answer with headers off: the bytes of a reply to `service` with
/// no identifier before them, or a numbered part of a long one ("0: 49 02 01").
fn headerless(line: &str, service: u8) -> bool {
    let mut tokens = unprefixed(line).split_ascii_whitespace();
    let first = tokens.next().unwrap_or_default();
    let positive = format!("{:02X}", service + 0x40);
    let byte = |token: &str| token.len() == 2 && token.bytes().all(|b| b.is_ascii_hexdigit());
    first == "0:" || (first == positive || first == "7F") && tokens.all(byte)
}

/// One line with headers on: "7E8 06 41 00 BE 3F A8 13 00".
fn frame(line: &str, extended: bool) -> Result<(CanId, Vec<u8>), ElmError> {
    let (id, tokens) = split_id(line, extended);
    let bytes = tokens
        .map(|token| match token.len() {
            2 if token.bytes().all(|b| b.is_ascii_hexdigit()) => {
                u8::from_str_radix(token, 16).map_err(|_| ElmError::Garbled)
            }
            _ => Err(ElmError::Garbled),
        })
        .collect::<Result<Vec<u8>, _>>()?;
    match id {
        Some(id) if (1..=8).contains(&bytes.len()) => Ok((id, bytes)),
        _ => Err(ElmError::Garbled),
    }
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

/// Whether a frame of `length` bytes, of which `used` carry the message, lost
/// nothing. Standard OBD frames always have eight bytes (ISO 15765-4); other
/// units may also cut a frame to what it uses.
fn whole(length: usize, used: usize, standard: bool) -> bool {
    length == 8 || (!standard && length == used)
}

impl Sender {
    fn add(&mut self, frame: &[u8], standard: bool) -> Result<(), ElmError> {
        let (&first, rest) = frame.split_first().ok_or(ElmError::Garbled)?;
        let low = usize::from(first & 0x0F);
        match first >> 4 {
            // A whole message in one frame: at most 7 bytes, then padding.
            0 if self.long.is_none() => {
                if !(1..=7).contains(&low) {
                    return Err(ElmError::Garbled);
                }
                let data = rest
                    .get(..low)
                    .filter(|_| whole(frame.len(), 1 + low, standard));
                self.messages
                    .push(data.ok_or(ElmError::Truncated)?.to_vec());
            }
            // The first frame of a long message holds its length and 6 bytes.
            1 if self.long.is_none() => {
                let (&second, data) = rest.split_first().ok_or(ElmError::Truncated)?;
                let length = low << 8 | usize::from(second);
                if length < 8 {
                    return Err(ElmError::Garbled);
                }
                if data.len() != 6 {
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
                let wanted = (long.length - long.data.len()).min(7);
                let in_order = low == usize::from(long.next);
                let data = rest
                    .get(..wanted)
                    .filter(|_| in_order && whole(frame.len(), 1 + wanted, standard));
                long.data.extend(data.ok_or(ElmError::Truncated)?);
                long.next = (long.next + 1) % 16;
                if long.data.len() == long.length {
                    self.messages.extend(self.long.take().map(|done| done.data));
                }
            }
            0 | 1 => return Err(ElmError::Truncated),
            _ => return Err(ElmError::Garbled),
        }
        Ok(())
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

/// Turns the text before the prompt into messages.
///
/// A line that is not a frame spoils the whole reply. A broken sequence spoils
/// the reply of its sender only, so that the others can still be read.
pub fn parse_reply(text: &str, extended: bool) -> Result<Replies, ElmError> {
    let mut senders: BTreeMap<CanId, Sender> = BTreeMap::new();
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
        let (id, bytes) = frame(line, extended)?;
        let sender = senders.entry(id).or_default();
        if sender.damaged.is_none() {
            sender.damaged = sender.add(&bytes, id.is_obd_answer()).err();
        }
    }
    let replies: Replies = senders
        .into_iter()
        .map(|(id, sender)| (id, sender.finish()))
        .collect();
    if let Some(error) = failure {
        // "Please wait" followed by silence is not the same as silence.
        let waiting = lines(text).any(|line| pending_from(line, extended).is_some());
        return Err(match error {
            ElmError::NoData if waiting => ElmError::Pending,
            other => other,
        });
    }
    if replies.is_empty() {
        return Err(ElmError::Empty);
    }
    Ok(replies)
}

/// How long to wait for the prompt that ends a reply.
#[derive(Clone, Copy)]
struct Timeouts {
    adapter: Duration,
    reset: Duration,
    /// Silence that ends the wait for a late answer before a second reset.
    quiet: Duration,
    car: Duration,
    /// Pauses before a busy unit is asked again, once for each.
    busy: [Duration; 3],
    /// Allowed from each "response pending" on.
    pending: Duration,
    /// Never longer than this, however often a module asks for time.
    total: Duration,
}

const TIMEOUTS: Timeouts = Timeouts {
    adapter: Duration::from_secs(3),
    reset: Duration::from_secs(5),
    quiet: Duration::from_secs(1),
    car: Duration::from_secs(5),
    busy: [
        Duration::from_millis(200),
        Duration::from_millis(400),
        Duration::from_millis(800),
    ],
    // Gaps of 6 s have been seen between two "response pending".
    pending: Duration::from_secs(10),
    total: Duration::from_secs(30),
};

/// What each control unit answered to one request.
pub type Answers = BTreeMap<CanId, Result<Vec<u8>, ElmError>>;

/// One adapter connection. Methods take `&mut self`: one request at a time.
pub struct Elm {
    transport: Box<dyn Transport>,
    dead: bool,
    timeouts: Timeouts,
    /// Bytes that came after the last prompt.
    leftover: Vec<u8>,
    /// Every control unit that has sent anything on this connection.
    heard_from: BTreeSet<CanId>,
    /// Whether 29-bit identifiers were selected.
    extended: bool,
    /// Whether the adapter accepted "echo off".
    echo_off: bool,
    /// Whether the adapter was told to wait long for each answer.
    long_wait: bool,
}

fn connection(error: std::io::Error) -> ElmError {
    ElmError::Connection(error.to_string())
}

/// The name an adapter may be shown with. Everything else it says at reset,
/// which could be anything, is dropped.
fn adapter_name(line: &str) -> Option<String> {
    let version = line.split_once("ELM327 v")?.1.split_whitespace().next()?;
    let digits =
        |part: &str| (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    let number = version.strip_suffix(|c: char| c.is_ascii_lowercase());
    let (major, minor) = number.unwrap_or(version).split_once('.')?;
    (digits(major) && digits(minor)).then(|| format!("ELM327 v{version}"))
}

/// The adapter's name from its answer to a reset, or why there is none.
fn identified(reply: &str) -> Result<String, ElmError> {
    if let Some(name) = lines(reply).find_map(adapter_name) {
        return Ok(name);
    }
    // A wrong serial speed gives bytes that no adapter prints.
    let readable = reply
        .chars()
        .all(|c| c.is_ascii_graphic() || c.is_ascii_whitespace());
    let another_name = lines(reply)
        .any(|line| line != "ATZ" && !line.contains("ELM327") && failure_line(line).is_none());
    Err(match readable && another_name {
        true => ElmError::NotElm327,
        false => ElmError::Garbled,
    })
}

fn is_busy(answer: &Result<Vec<u8>, ElmError>) -> bool {
    *answer == Err(ElmError::Negative(BUSY))
}

/// Takes the answers to a repeated request. What a unit has already answered
/// stays; only those that were busy, or silent, are filled in.
fn take_over(answers: &mut Answers, again: Answers) {
    for (id, answer) in again {
        if answers.get(&id).is_none_or(is_busy) {
            answers.insert(id, answer);
        }
    }
}

impl Elm {
    /// Resets the adapter, sets the reply format the parser expects and selects
    /// the one protocol. Returns the adapter's own name.
    pub fn start(transport: Box<dyn Transport>) -> Result<(Elm, String), ElmError> {
        Elm::new(transport, TIMEOUTS).set_up()
    }

    fn new(transport: Box<dyn Transport>, timeouts: Timeouts) -> Elm {
        Elm {
            transport,
            dead: false,
            timeouts,
            leftover: Vec::new(),
            heard_from: BTreeSet::new(),
            extended: false,
            echo_off: false,
            long_wait: false,
        }
    }

    fn set_up(mut self) -> Result<(Elm, String), ElmError> {
        let name = self.reset_twice()?;
        for command in [
            AtCommand::EchoOff,
            AtCommand::LinefeedsOff,
            AtCommand::SpacesOn,
            AtCommand::HeadersOn,
            AtCommand::LengthDigitOff,
            AtCommand::AutoFormatOn,
            AtCommand::AutoFlowControlOn,
            AtCommand::ProtocolCan500,
        ] {
            self.configure(command)?;
        }
        Ok((self, name))
    }

    pub fn source(&self) -> Source {
        self.transport.source()
    }

    pub fn heard_from(&self) -> &BTreeSet<CanId> {
        &self.heard_from
    }

    fn reset(&mut self) -> Result<String, ElmError> {
        let text = self.exchange(&Command::Adapter(AtCommand::Reset), self.timeouts.reset)?;
        identified(&text)
    }

    /// The first reset can be lost, or be answered by what the adapter was still
    /// doing, so a second one is tried after the line has gone quiet.
    fn reset_twice(&mut self) -> Result<String, ElmError> {
        let outcome = match self.reset() {
            Err(ElmError::Garbled | ElmError::NotElm327 | ElmError::Timeout) => {
                self.settle()?;
                self.reset()
            }
            first => first,
        };
        outcome.map_err(|e| match e {
            ElmError::Garbled | ElmError::Timeout => ElmError::NoAdapter,
            other => other,
        })
    }

    /// Drops what still arrives, so that a late answer is not taken for the
    /// answer to the next reset.
    fn settle(&mut self) -> Result<(), ElmError> {
        let started = Instant::now();
        while started.elapsed() < self.timeouts.reset {
            let late = self.transport.receive(self.timeouts.quiet);
            if late.map_err(connection)?.is_none() {
                break;
            }
        }
        // Only resets were sent so far, and a reset restores a known state.
        self.dead = false;
        self.leftover.clear();
        Ok(())
    }

    /// Sends a setting and requires the adapter to accept it.
    pub fn configure(&mut self, command: AtCommand) -> Result<(), ElmError> {
        let unsupported = || {
            let name = Command::Adapter(command).wire();
            ElmError::Unsupported(name.trim().to_owned())
        };
        let text = self
            .exchange(&Command::Adapter(command), self.timeouts.adapter)
            .map_err(|e| match e {
                ElmError::UnknownCommand => unsupported(),
                other => other,
            })?;
        if lines(&text).any(|line| line == "OK") {
            self.extended |= matches!(command, AtCommand::ProtocolCan500Extended);
            self.echo_off |= matches!(command, AtCommand::EchoOff);
            Ok(())
        } else {
            self.dead = true;
            Err(unsupported())
        }
    }

    /// Supply voltage measured by the adapter itself.
    pub fn voltage(&mut self) -> Result<f64, ElmError> {
        let command = Command::Adapter(AtCommand::Voltage);
        let text = self.exchange(&command, self.timeouts.adapter)?;
        lines(&text)
            .next()
            .and_then(|answer| answer.strip_suffix('V'))
            .and_then(|number| number.trim_end().parse::<f64>().ok())
            .filter(|volts| volts.is_finite())
            .ok_or(ElmError::Garbled)
    }

    /// Sends a request and checks each control unit's reply against it. A unit
    /// that says it is busy is asked again, after growing pauses.
    pub fn request(&mut self, request: &Request) -> Result<Answers, ElmError> {
        // Fault codes can take a unit seconds, and by default the adapter stops
        // listening soon after the last frame, which may be "response pending".
        if matches!(request.bytes()[0], 0x03 | 0x07 | 0x0A) {
            self.wait_longer()?;
        }
        let mut answers = self.ask(request)?;
        for pause in self.timeouts.busy {
            if self.dead || !answers.values().any(is_busy) {
                break;
            }
            std::thread::sleep(pause);
            match self.ask(request) {
                Ok(again) => take_over(&mut answers, again),
                Err(e) if e.is_fatal() => return Err(e),
                Err(_) => break,
            }
        }
        Ok(answers)
    }

    fn wait_longer(&mut self) -> Result<(), ElmError> {
        if !self.long_wait {
            self.configure(AtCommand::FixedTiming)?;
            self.configure(AtCommand::LongTimeout)?;
            self.long_wait = true;
        }
        Ok(())
    }

    /// One request, sent once.
    fn ask(&mut self, request: &Request) -> Result<Answers, ElmError> {
        let text = self.exchange(&Command::Car(request), self.timeouts.car)?;
        // Noted from the lines themselves, so that nothing wrong with the rest
        // of the reply can make a busy unit be forgotten.
        let extended = self.extended;
        let waiting: BTreeSet<CanId> = lines(&text)
            .filter_map(|line| pending_from(line, extended))
            .collect();
        let replies = parse_reply(&text, extended)
            .inspect_err(|e| self.dead |= e.is_fatal() || !waiting.is_empty())?;
        let answers: Answers = replies
            .into_iter()
            .map(|(id, reply)| (id, reply.and_then(|m| match_reply(request, m))))
            .collect();
        // A unit that is still busy would answer on top of the next request. Only
        // its own final answer to this request settles that.
        let settled = |id| matches!(answers.get(id), Some(Ok(_) | Err(ElmError::Negative(_))));
        self.dead |= !waiting.iter().all(settled);
        // Nor is it safe to go on after a reply that does not fit the request.
        let misfit = |a: &Result<Vec<u8>, ElmError>| a.as_ref().is_err_and(ElmError::is_fatal);
        self.dead |= answers.values().any(misfit);
        Ok(answers)
    }

    /// Like [`Elm::request`], for a module that alone may answer.
    pub fn request_from(&mut self, id: CanId, request: &Request) -> Result<Vec<u8>, ElmError> {
        let mut answers = self.request(request)?;
        let answer = answers.remove(&id);
        if !answers.is_empty() {
            self.dead = true;
            return Err(ElmError::Mismatch);
        }
        answer.unwrap_or(Err(ElmError::NoData))
    }

    /// Gives the connection up: the caller no longer knows what state it is in.
    pub fn abandon(&mut self) {
        self.dead = true;
    }

    /// Writes one command and collects the text up to the prompt.
    fn exchange(&mut self, command: &Command, limit: Duration) -> Result<String, ElmError> {
        if self.dead {
            return Err(ElmError::Dead);
        }
        let reset = matches!(command, Command::Adapter(AtCommand::Reset));
        // A reset restores a known state, so what was waiting before it is moot.
        let waiting = self.waiting_input().inspect_err(|_| self.dead = true)?;
        if let Some(error) = unexplained(&waiting).filter(|_| !reset) {
            self.dead = true;
            return Err(error);
        }
        let mut received = Vec::new();
        let outcome = self
            .transport
            // A write that failed may have written part of the command.
            .send(command)
            .map_err(connection)
            .and_then(|()| self.read_to_prompt(limit, &mut received));
        let end = received.iter().position(|b| *b == b'>');
        let text = String::from_utf8_lossy(&received[..end.unwrap_or(received.len())]);
        if matches!(command, Command::Car(_)) {
            let extended = self.extended;
            let heard = lines(&text).filter_map(|line| sender(line, extended));
            self.heard_from.extend(heard);
        }
        outcome.inspect_err(|_| self.dead = true)?;
        self.leftover = received.split_off(end.map_or(received.len(), |end| end + 1));
        let text = String::from_utf8_lossy(&received[..end.unwrap_or(received.len())]);
        if let Some(error) = self.doubt(command, &text).filter(|_| !reset) {
            self.dead = true;
            return Err(error);
        }
        Ok(text.into_owned())
    }

    /// Why a reply leaves the state of the connection unknown, if it does.
    fn doubt(&self, command: &Command, text: &str) -> Option<ElmError> {
        if lines(text).next().is_none() {
            Some(ElmError::Empty)
        } else if self.settings_lost(command, text) {
            Some(ElmError::AdapterReset)
        } else {
            lines(text)
                .filter_map(failure_line)
                .find(ElmError::is_fatal)
        }
    }

    /// Whether the adapter is back in its power-on state without having said so:
    /// it repeats the command, which "echo off" forbids, or answers without
    /// identifiers, which "headers on" forbids.
    fn settings_lost(&self, command: &Command, text: &str) -> bool {
        let sent = command.wire();
        let echoed = self.echo_off && lines(text).any(|line| line == sent.trim_end());
        let bare = match command {
            Command::Car(request) => lines(text).any(|line| headerless(line, request.bytes()[0])),
            Command::Adapter(_) => false,
        };
        echoed || bare
    }

    /// Everything that has arrived since the last prompt, without waiting.
    fn waiting_input(&mut self) -> Result<Vec<u8>, ElmError> {
        let mut waiting = std::mem::take(&mut self.leftover);
        while waiting.len() <= MAX_REPLY_BYTES {
            match self.transport.receive(Duration::ZERO).map_err(connection)? {
                Some(chunk) if !chunk.is_empty() => waiting.extend(chunk),
                _ => return Ok(waiting),
            }
        }
        Err(ElmError::Unexpected)
    }

    /// How much longer a complete line of an unfinished reply earns, if any.
    fn grace(&self, line: &str, limit: Duration) -> Option<Duration> {
        if pending_from(line, self.extended).is_some() {
            return Some(self.timeouts.pending);
        }
        let (_, bytes) = frame(unprefixed(line), self.extended).ok()?;
        // a first or following frame of a long reply
        matches!(bytes[0] >> 4, 1 | 2).then_some(limit)
    }

    /// Collects bytes until the prompt is among them.
    fn read_to_prompt(&mut self, limit: Duration, received: &mut Vec<u8>) -> Result<(), ElmError> {
        let started = Instant::now();
        let mut deadline = limit;
        let mut earned = 0;
        loop {
            let left = deadline
                .checked_sub(started.elapsed())
                .filter(|left| !left.is_zero())
                .ok_or(ElmError::Timeout)?;
            let chunk = self.transport.receive(left).map_err(connection)?;
            let chunk = chunk.ok_or(ElmError::Timeout)?;
            // The adapter may insert zero bytes, which carry no meaning.
            received.extend(chunk.into_iter().filter(|b| *b != 0));
            if received.contains(&b'>') {
                return Ok(());
            }
            // A unit that asks for time, or a long reply that is still coming
            // in, starts the wait again.
            let text = String::from_utf8_lossy(received);
            let graces: Vec<Duration> = text
                .split_inclusive('\r')
                .filter(|line| line.ends_with('\r'))
                .filter_map(|line| self.grace(line.trim(), limit))
                .collect();
            if let Some(&grace) = graces.get(earned..).and_then(|new| new.iter().max()) {
                earned = graces.len();
                let renewed = started.elapsed() + grace;
                deadline = deadline.max(renewed.min(self.timeouts.total));
            }
            if received.len() > MAX_REPLY_BYTES {
                return Err(ElmError::Garbled);
            }
        }
    }
}

const MAX_REPLY_BYTES: usize = 64 * 1024;

/// What it means that bytes arrived when none were due. Blank space and a bare
/// prompt mean nothing; anything else leaves the adapter's state unknown.
fn unexplained(bytes: &[u8]) -> Option<ElmError> {
    let text = String::from_utf8_lossy(bytes).replace(['>', '\0'], "\r");
    let first = lines(&text).next()?;
    Some(
        failure_line(first)
            .filter(ElmError::is_fatal)
            .unwrap_or(ElmError::Unexpected),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io;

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
            "1F402E80 04 62 F1 20 41\r",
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
        assert_eq!(pending_from("1F 40 2E 80 03 7F 22 78", true), Some(id));
        assert_eq!(pending_from("1F 40 2E 80 03 7F 22 78", false), None);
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
        let mut text = String::from("652 10 7E 00 00 00 00 00 00\r");
        for i in 1..=18 {
            text.push_str(&format!("652 2{:X} 01 01 01 01 01 01 01\r", i % 16));
        }
        let message = parse_reply(&text, false)
            .unwrap()
            .remove(&CanId::standard(0x652))
            .unwrap()
            .unwrap();
        assert_eq!(message[0].len(), 126);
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

    /// Delivers each piece after its delay, as a slow car would.
    struct Timed(Vec<(u64, &'static str)>);

    impl Transport for Timed {
        fn send(&mut self, _: &Command) -> io::Result<()> {
            Ok(())
        }
        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            if self.0.is_empty() || Duration::from_millis(self.0[0].0) > timeout {
                return Ok(None);
            }
            let (delay, text) = self.0.remove(0);
            std::thread::sleep(Duration::from_millis(delay));
            Ok(Some(text.as_bytes().to_vec()))
        }
        fn source(&self) -> Source {
            Source::Simulator
        }
    }

    fn timed(pieces: Vec<(u64, &'static str)>, total: u64) -> Result<Answers, ElmError> {
        let ms = Duration::from_millis;
        let timeouts = Timeouts {
            car: ms(150),
            pending: ms(200),
            total: ms(total),
            ..TIMEOUTS
        };
        let mut elm = Elm::new(Box::new(Timed(pieces)), timeouts);
        elm.request(&Request::read_identifier(0xF190))
    }

    #[test]
    fn each_pending_reply_starts_the_wait_again_up_to_a_limit() {
        let wait = "652 03 7F 22 78\r";
        let pieces = vec![
            (100, wait),
            (120, wait),
            (120, wait),
            (120, wait),
            (120, "652 04 62 F1 90 41\r>"),
        ];
        let answers = timed(pieces.clone(), 2000).unwrap();
        assert_eq!(
            answers[&CanId::standard(0x652)],
            Ok(vec![0x62, 0xF1, 0x90, 0x41])
        );
        assert_eq!(timed(pieces, 300), Err(ElmError::Timeout));
    }

    #[test]
    fn a_long_reply_that_still_streams_is_not_cut_off() {
        let frames = vec![
            (100, "652 10 14 62 F1 90 41 42 43\r"),
            (100, "652 21 44 45 46 47 48 49 4A\r"),
            (100, "652 22 4B 4C 4D 4E 4F 50 51\r>"),
        ];
        let answers = timed(frames.clone(), 2000).unwrap();
        let answer = answers[&CanId::standard(0x652)].as_ref().unwrap();
        assert_eq!(answer.len(), 20);
        assert_eq!(timed(frames, 250), Err(ElmError::Timeout));
        // lines that are no part of a long reply earn no extra time
        let chatter = vec![(100, "7E8 02 43 00 00 00 00 00 00\r"); 3];
        assert_eq!(timed(chatter, 2000), Err(ElmError::Timeout));
    }

    #[test]
    fn a_pending_unit_gets_more_than_the_longest_gap_seen() {
        assert!(TIMEOUTS.pending >= Duration::from_secs(10));
    }

    /// An adapter that answers each command with the next list of pieces, each
    /// after its delay.
    struct Scripted {
        answers: VecDeque<Vec<(u64, &'static str)>>,
        coming: VecDeque<(u64, &'static str)>,
    }

    impl Transport for Scripted {
        fn send(&mut self, _: &Command) -> io::Result<()> {
            let answer = self.answers.pop_front();
            self.coming
                .extend(answer.unwrap_or_else(|| vec![(0, "OK\r\r>")]));
            Ok(())
        }
        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            let Some((delay, text)) = self.coming.front_mut() else {
                std::thread::sleep(timeout);
                return Ok(None);
            };
            let wait = Duration::from_millis(*delay);
            if wait > timeout {
                std::thread::sleep(timeout);
                *delay -= timeout.as_millis() as u64;
                return Ok(None);
            }
            std::thread::sleep(wait);
            let chunk = text.as_bytes().to_vec();
            self.coming.pop_front();
            Ok(Some(chunk))
        }
        fn source(&self) -> Source {
            Source::Vehicle
        }
    }

    fn set_up(answers: Vec<Vec<(u64, &'static str)>>) -> Result<String, ElmError> {
        let adapter = Scripted {
            answers: answers.into(),
            coming: VecDeque::new(),
        };
        let timeouts = Timeouts {
            reset: Duration::from_millis(200),
            quiet: Duration::from_millis(100),
            ..TIMEOUTS
        };
        let elm = Elm::new(Box::new(adapter), timeouts);
        elm.set_up().map(|(_, name)| name)
    }

    const BANNER: (u64, &str) = (0, "ELM327 v1.5\r\r>");

    #[test]
    fn one_lost_reset_is_sent_again() {
        let name = set_up(vec![vec![], vec![BANNER]]);
        assert_eq!(name.as_deref(), Ok("ELM327 v1.5"));
    }

    #[test]
    fn a_stale_reply_and_a_late_banner_do_not_spoil_the_reset() {
        let late = vec![(0, "NO DATA\r\r>"), (30, "ELM327 v1.5\r\r>")];
        let name = set_up(vec![late, vec![BANNER]]);
        assert_eq!(name.as_deref(), Ok("ELM327 v1.5"));
    }

    #[test]
    fn a_mute_adapter_hints_at_the_serial_speed() {
        for answers in [vec![vec![], vec![]], vec![vec![(0, "\u{fffd}x\r>")]; 2]] {
            let error = set_up(answers).unwrap_err().to_string();
            assert!(
                error.contains("speed") && error.contains("115200"),
                "{error}"
            );
        }
    }
}
