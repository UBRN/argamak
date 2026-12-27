//! One connection to an ELM327, and one request at a time. When the state of the
//! adapter or of a request is not certain, the connection is lost and nothing more is sent.

use super::change_request::ChangeRequest;
use super::command::{AtCommand, Command};
use super::error::{ElmError, failure_line};
use super::frames::{self, Shape, frame, headerless, lines, pending_from, sender, unprefixed};
use super::guard::Request;
use super::reply::{BUSY, match_reply};
use crate::common::{Instant, Source, sleep};
use crate::knowledge::CanId;
use crate::link::{ChangeTransport, Transport};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// How long to wait for the prompt that ends a reply.
#[derive(Clone, Copy)]
pub(super) struct Timeouts {
    adapter: Duration,
    pub(super) reset: Duration,
    /// Silence that ends the wait for a late answer before a second reset.
    pub(super) quiet: Duration,
    car: Duration,
    /// Pauses before a busy unit is asked again, once for each.
    busy: [Duration; 3],
    /// Allowed from each "response pending" on.
    pending: Duration,
    /// Never longer than this, however often a module asks for time.
    total: Duration,
}

pub(super) const TIMEOUTS: Timeouts = Timeouts {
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
pub struct Elm<T: Transport + ?Sized = dyn Transport> {
    pub(super) transport: Box<T>,
    /// What first made the state of the connection uncertain. Nothing is sent after that.
    pub(super) lost: Option<String>,
    pub(super) timeouts: Timeouts,
    /// Bytes that came after the last prompt.
    pub(super) leftover: Vec<u8>,
    /// Every control unit that has sent anything on this connection.
    heard_from: BTreeSet<CanId>,
    shape: Shape,
    /// Whether the adapter accepted "echo off".
    echo_off: bool,
    /// Whether the adapter was told to wait long for each answer.
    long_wait: bool,
}

pub(super) fn connection(error: std::io::Error) -> ElmError {
    ElmError::Connection(error.to_string())
}

fn is_busy(answer: &Result<Vec<u8>, ElmError>) -> bool {
    *answer == Err(ElmError::Negative(BUSY))
}

/// Takes the answers to a repeated request. What a unit has already answered
/// stays, also when it is silent now; only what was missing or wrong is filled in.
fn take_over(answers: &mut Answers, again: Answers) {
    for (id, answer) in again {
        if answers.get(&id).is_none_or(Result::is_err) {
            answers.insert(id, answer);
        }
    }
}

impl<T: Transport + ?Sized> Elm<T> {
    pub(super) fn new(transport: Box<T>, timeouts: Timeouts) -> Elm<T> {
        Elm {
            transport,
            lost: None,
            timeouts,
            leftover: Vec::new(),
            heard_from: BTreeSet::new(),
            shape: Shape::default(),
            echo_off: false,
            long_wait: false,
        }
    }

    pub fn source(&self) -> Source {
        self.transport.source()
    }

    /// What made the connection uncertain, if anything did.
    pub fn lost(&self) -> Option<&str> {
        self.lost.as_deref()
    }

    pub fn heard_from(&self) -> &BTreeSet<CanId> {
        &self.heard_from
    }

    /// Sends a setting and requires the adapter to accept it.
    pub fn configure(&mut self, command: AtCommand) -> Result<(), ElmError> {
        let unsupported =
            || ElmError::Unsupported(Command::Adapter(command).line().text().to_owned());
        let text = self
            .exchange(&Command::Adapter(command), self.timeouts.adapter)
            .map_err(|e| match e {
                ElmError::UnknownCommand => unsupported(),
                other => other,
            })?;
        if lines(&text).any(|line| line == "OK") {
            self.shape.extended |= matches!(command, AtCommand::ProtocolCan500Extended);
            self.echo_off |= matches!(command, AtCommand::EchoOff);
            Ok(())
        } else {
            let error = unsupported();
            self.abandon(&error);
            Err(error)
        }
    }

    /// Supply voltage measured by the adapter itself.
    pub fn voltage(&mut self) -> Result<f64, ElmError> {
        let command = Command::Adapter(AtCommand::Voltage);
        let text = self
            .exchange(&command, self.timeouts.adapter)
            .inspect_err(|e| {
                // A clear answer: this adapter cannot measure. Nothing else is in doubt.
                if *e == ElmError::UnknownCommand {
                    self.lost = None;
                }
            })?;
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
        // Fault codes, what was kept with them, test results and the vehicle number can take a unit seconds, and by default the
        // adapter stops listening soon after the last frame, which may be "response pending".
        if matches!(request.service(), 0x02 | 0x03 | 0x06 | 0x07 | 0x09 | 0x0A) {
            self.wait_longer()?;
        }
        let mut answers = self.ask(request)?;
        for pause in self.timeouts.busy {
            if self.lost.is_some() || !answers.values().any(is_busy) {
                break;
            }
            sleep(pause);
            match self.ask(request) {
                Ok(again) => take_over(&mut answers, again),
                Err(e) if e.is_fatal() => return Err(e),
                // The first answers stay, each with what was wrong with it.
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

    /// One request. A standard unit fills each frame to eight bytes, so a shorter one has lost
    /// something, or the unit does not fill them. Then the request is sent again: a unit that gives
    /// the very same short frame twice does not fill them.
    fn ask(&mut self, request: &Request) -> Result<Answers, ElmError> {
        let mut text = self.exchange(&Command::Car(request), self.timeouts.car)?;
        let mut answers = self.judge(&request.bytes(), &text)?;
        for _ in 0..REPEATS_FOR_SHORT_FRAMES {
            let short = self.shape.doubtful(&text);
            if self.lost.is_some() || short.is_empty() {
                break;
            }
            let again = self.exchange(&Command::Car(request), self.timeouts.car)?;
            let repeated = self.shape.doubtful(&again);
            let alike = short
                .iter()
                .filter(|(id, line)| repeated.get(id) == Some(line));
            let unfilled: Vec<CanId> = alike.map(|(id, _)| *id).collect();
            self.shape.unfilled.extend(unfilled);
            match self.judge(&request.bytes(), &again) {
                Ok(more) => take_over(&mut answers, more),
                Err(e) if e.is_fatal() => return Err(e),
                // The first answers stay, each with what was wrong with it.
                Err(_) => break,
            }
            text = again;
        }
        Ok(answers)
    }

    /// What each unit answered to `sent`, and whether it is safe to go on.
    fn judge(&mut self, sent: &[u8], text: &str) -> Result<Answers, ElmError> {
        // Noted from the lines themselves, so that nothing wrong with the rest
        // of the reply can make a busy unit be forgotten.
        let extended = self.shape.extended;
        let waiting: BTreeSet<CanId> = lines(text)
            .filter_map(|line| pending_from(line, extended))
            .collect();
        let replies = frames::parse(text, &mut self.shape).inspect_err(|e| {
            if e.is_fatal() || !waiting.is_empty() {
                self.abandon(e);
            }
        })?;
        let answers: Answers = replies
            .into_iter()
            .map(|(id, reply)| (id, reply.and_then(|m| match_reply(sent, m))))
            .collect();
        // A unit that is still busy would answer on top of the next request. Only
        // its own final answer to this request settles that.
        let settled = |id| matches!(answers.get(id), Some(Ok(_) | Err(ElmError::Negative(_))));
        if !waiting.iter().all(settled) {
            self.abandon(&ElmError::Pending);
        }
        // Nor is it safe to go on after a reply that does not fit the request.
        let errors = answers.values().filter_map(|answer| answer.as_ref().err());
        if let Some(misfit) = errors.into_iter().find(|e| e.is_fatal()) {
            self.abandon(misfit);
        }
        Ok(answers)
    }

    /// Like [`Elm::request`], for a module that alone may answer.
    pub fn request_from(&mut self, id: CanId, request: &Request) -> Result<Vec<u8>, ElmError> {
        let answers = self.request(request)?;
        self.only_from(id, answers)
    }

    fn only_from(&mut self, id: CanId, mut answers: Answers) -> Result<Vec<u8>, ElmError> {
        let answer = answers.remove(&id);
        if !answers.is_empty() {
            self.abandon(&ElmError::Mismatch);
            return Err(ElmError::Mismatch);
        }
        answer.unwrap_or(Err(ElmError::NoData))
    }

    /// Gives the connection up: nobody knows what state it is in after `cause`. The first cause is
    /// the one that is remembered.
    pub fn abandon(&mut self, cause: &ElmError) {
        self.lost.get_or_insert_with(|| cause.to_string());
    }

    /// Writes one command and collects the text up to the prompt.
    pub(super) fn exchange(
        &mut self,
        command: &Command,
        limit: Duration,
    ) -> Result<String, ElmError> {
        let line = command.line();
        let sent = Sent {
            text: line.text(),
            reset: matches!(command, Command::Adapter(AtCommand::Reset)),
            service: match command {
                Command::Car(request) => Some(request.service()),
                Command::Adapter(_) => None,
            },
        };
        self.carry(&sent, limit, |link| link.send(&line))
    }

    /// Checks that the line is quiet, sends, and collects the text up to the prompt.
    fn carry(
        &mut self,
        sent: &Sent,
        limit: Duration,
        send: impl FnOnce(&mut T) -> std::io::Result<()>,
    ) -> Result<String, ElmError> {
        if let Some(cause) = &self.lost {
            return Err(ElmError::Dead(cause.clone()));
        }
        // A reset restores a known state, so what was waiting before it is moot.
        let waiting = self.waiting_input().inspect_err(|e| self.abandon(e))?;
        if let Some(error) = unexplained(&waiting).filter(|_| !sent.reset) {
            self.abandon(&error);
            return Err(error);
        }
        let mut received = Vec::new();
        // A write that failed may have written part of the command.
        let outcome = send(&mut self.transport)
            .map_err(connection)
            .and_then(|()| self.read_to_prompt(limit, &mut received));
        let text = String::from_utf8_lossy(before_prompt(&received));
        if sent.service.is_some() {
            let extended = self.shape.extended;
            let heard = lines(&text).filter_map(|line| sender(line, extended));
            self.heard_from.extend(heard);
        }
        outcome.inspect_err(|e| self.abandon(e))?;
        let text = text.into_owned();
        // Everything after the prompt.
        self.leftover = received
            .splitn(2, |b| *b == b'>')
            .skip(1)
            .flatten()
            .copied()
            .collect();
        if let Some(error) = self.doubt(sent, &text).filter(|_| !sent.reset) {
            self.abandon(&error);
            return Err(error);
        }
        Ok(text)
    }

    /// Why a reply leaves the state of the connection unknown, if it does.
    fn doubt(&self, sent: &Sent, text: &str) -> Option<ElmError> {
        if lines(text).next().is_none() {
            Some(ElmError::Empty)
        } else if self.settings_lost(sent, text) {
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
    fn settings_lost(&self, sent: &Sent, text: &str) -> bool {
        let echoed = self.echo_off && lines(text).any(|line| line == sent.text);
        let bare = |service| lines(text).any(|line| headerless(line, service));
        echoed || sent.service.is_some_and(bare)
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
        if pending_from(line, self.shape.extended).is_some() {
            return Some(self.timeouts.pending);
        }
        let (_, bytes) = frame(unprefixed(line), self.shape.extended).ok()?;
        // a first or following frame of a long reply
        matches!(bytes.first()? >> 4, 1 | 2).then_some(limit)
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
                let renewed = started.elapsed().saturating_add(grace);
                deadline = deadline.max(renewed.min(self.timeouts.total));
            }
            if received.len() > MAX_REPLY_BYTES {
                return Err(ElmError::Garbled);
            }
        }
    }
}

/// A link may be used for another conversation, so it has to know when this one went wrong.
impl<T: Transport + ?Sized> Drop for Elm<T> {
    fn drop(&mut self) {
        if let Some(cause) = &self.lost {
            self.transport.give_up(cause);
        }
    }
}

impl Elm<dyn ChangeTransport> {
    /// Sends one request that changes something, once. It is never repeated, whatever comes back:
    /// after an error that is not a refusal, nobody knows whether the unit did it.
    pub fn change(&mut self, id: CanId, request: &ChangeRequest) -> Result<Vec<u8>, ElmError> {
        let line = request.line();
        let sent = Sent {
            text: line.text(),
            reset: false,
            service: Some(request.service()),
        };
        let text = self.carry(&sent, self.timeouts.car, |link| link.send_change(&line))?;
        let answers = self.judge(request.bytes(), &text)?;
        self.only_from(id, answers)
    }
}

/// What was sent, as far as the reply has to be judged by it.
struct Sent<'a> {
    text: &'a str,
    reset: bool,
    /// The service of a request to the car.
    service: Option<u8>,
}

/// Once for the comparison, and once more for a unit that was busy or silent the first time.
const REPEATS_FOR_SHORT_FRAMES: usize = 2;

const MAX_REPLY_BYTES: usize = 64 * 1024;

/// What arrived up to the prompt that ends a reply.
fn before_prompt(received: &[u8]) -> &[u8] {
    received.split(|b| *b == b'>').next().unwrap_or_default()
}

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
    use crate::link::Line;
    use std::io;

    /// Delivers each piece after its delay, as a slow car would.
    struct Timed(Vec<(u64, &'static str)>);

    impl Transport for Timed {
        fn send(&mut self, _: &Line) -> io::Result<()> {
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
}
