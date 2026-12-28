//! One connection to an ELM327: a line goes out, and the text up to the prompt comes back. When the
//! state of the adapter or of a request is not certain, the connection is lost and nothing more is sent.

use super::command::{AtCommand, Command};
use super::error::{ElmError, failure_line, words_apart};
use super::frames::{Shape, frame, from_car, headerless, lines, sender, unprefixed};
use super::memory::Memory;
use super::question::{MOST_SENDS, Question};
use super::remains::{PENDING, refusals};
use crate::common::{Instant, Source};
use crate::knowledge::CanId;
use crate::link::Transport;
use std::collections::BTreeSet;
use std::time::Duration;

/// How long to wait for the prompt that ends a reply.
#[derive(Clone, Copy)]
pub(super) struct Timeouts {
    adapter: Duration,
    pub(super) reset: Duration,
    /// Silence that ends the wait for a late answer before a second reset.
    pub(super) quiet: Duration,
    pub(super) car: Duration,
    /// Pauses before a busy unit is asked again, once for each.
    pub(super) busy: [Duration; 3],
    /// Allowed from each "response pending" on.
    pending: Duration,
    /// Never longer than this for one question, however often a module asks for time or is asked again.
    pub(super) total: Duration,
    /// How long is listened behind the last answer of a conversation: Bluetooth delivers in pieces, and an
    /// adapter that sent something else first waits up to a second for the answer itself.
    pub(super) behind: Duration,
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
    behind: Duration::from_millis(1100),
};

/// The supply of a car with a 12 V battery, from a weak one while the engine is started to a strong charger.
const VOLTS: std::ops::RangeInclusive<f64> = 6.0..=18.0;

/// One adapter connection. Methods take `&mut self`: one request at a time.
pub struct Elm<T: Transport + ?Sized = dyn Transport> {
    pub(super) transport: Box<T>,
    /// What first made the state of the connection uncertain. Nothing is sent after that.
    pub(super) lost: Option<String>,
    pub(super) timeouts: Timeouts,
    /// Bytes that came after the last prompt. Whatever is still here when the connection goes is kept.
    pub(super) leftover: Vec<u8>,
    /// What went wrong while nothing was due, and that no words of a unit tell.
    pub(super) ended: Option<ElmError>,
    /// Every control unit that has sent anything on this connection.
    pub(super) heard_from: BTreeSet<CanId>,
    /// The module that alone is asked on this connection. `None` when it is the whole car.
    pub(super) module: Option<CanId>,
    pub(super) shape: Shape,
    /// Where everything goes that is heard here.
    pub(super) memory: Memory,
    pub(super) question: Question,
    /// How often the request of one question is sent at most.
    pub(super) most_sends: u8,
    /// Whether the whole car has answered here before, so that it is known who is there.
    pub(super) counted: bool,
    /// Whether the adapter has stopped to repeat what it is sent.
    echo_off: bool,
    /// Whether the adapter was told to wait long for each answer.
    long_wait: bool,
    /// Whether the adapter has said what it is. What cannot be read before that is no late answer: adapters
    /// print all kinds of things while they start.
    pub(super) named: bool,
    /// How many requests went out to the car.
    requests: usize,
    /// Whether it was listened long enough since something was sent.
    pub(super) heard_out: bool,
}

pub(super) fn connection(error: std::io::Error) -> ElmError {
    ElmError::Connection(error.to_string())
}

/// Whether the adapter says yes in a line. Some repeat the command before it or add their version.
fn is_yes(line: &str, command: &str) -> bool {
    let line = unprefixed(line.strip_prefix(command).unwrap_or(line));
    let line = line.strip_prefix("BUS INIT:").unwrap_or(line);
    let first = line.split_ascii_whitespace().next();
    first.is_some_and(|word| word.eq_ignore_ascii_case("OK"))
}

/// What stands behind the echo of what was sent. A lost line end joins the answer to it.
pub(super) fn behind_echo<'a>(line: &'a str, sent: &str) -> Option<&'a str> {
    let behind = line.strip_prefix(sent)?;
    // Not behind a space: a frame that lost its identifier can begin like a short request.
    (sent.starts_with("AT") || !behind.starts_with(' ')).then_some(behind)
}

/// "12.4V". Without the point a digit may be missing as well.
pub(super) fn volts(line: &str) -> Option<f64> {
    let number = line.strip_suffix(['V', 'v'])?.trim_end();
    let (whole, tenths) = number.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let number = number.parse().ok();
    number.filter(|_| digits(whole) && digits(tenths))
}

impl<T: Transport + ?Sized> Elm<T> {
    pub(super) fn new(transport: Box<T>, timeouts: Timeouts) -> Elm<T> {
        Elm {
            transport,
            lost: None,
            timeouts,
            leftover: Vec::new(),
            ended: None,
            heard_from: BTreeSet::new(),
            module: None,
            shape: Shape::default(),
            memory: Memory::default(),
            question: Question::new(),
            most_sends: MOST_SENDS,
            counted: false,
            echo_off: false,
            long_wait: false,
            named: false,
            requests: 0,
            heard_out: true,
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

    /// How many requests went out to the car on this connection. One that was refused before that, or whose
    /// settings failed, is not among them.
    pub fn requests(&self) -> usize {
        self.requests
    }

    /// Sends a setting and requires the adapter to accept it.
    pub fn configure(&mut self, command: AtCommand) -> Result<(), ElmError> {
        self.set(command).map_err(|e| match e {
            ElmError::UnknownCommand => unsupported(command),
            other => other,
        })
    }

    fn set(&mut self, command: AtCommand) -> Result<(), ElmError> {
        let line = Command::Adapter(command).line();
        let text = self.exchange(&Command::Adapter(command), self.timeouts.adapter)?;
        if !lines(&text).any(|answer| is_yes(answer, line.text())) {
            let error = unsupported(command);
            self.abandon(&error);
            return Err(error);
        }
        self.shape.extended |= matches!(command, AtCommand::ProtocolCan500Extended);
        // For good: the units go on to put the address of the tester in front, whatever the adapter does.
        self.shape.addressed |= matches!(command, AtCommand::ExtendedAddress(_));
        // The answer to "echo off", and in some adapters the next one, still begin with the command.
        self.echo_off |= !matches!(command, AtCommand::EchoOff);
        Ok(())
    }

    /// Makes the adapter wait long for each answer: by default it stops soon after the last frame, which
    /// may be "response pending". An adapter that does not know how is used all the same, and that is said.
    /// It may miss a slow unit, but silence is an error here and never an empty list.
    pub(super) fn wait_longer(&mut self) -> Result<(), ElmError> {
        if self.long_wait {
            return Ok(());
        }
        for command in [AtCommand::FixedTiming, AtCommand::LongTimeout] {
            match self.set(command) {
                Err(ElmError::UnknownCommand) => {
                    // A clear answer, so nothing is in doubt.
                    self.lost = None;
                    self.memory.add_note(format!(
                        "the adapter does not know the setting {}, which makes it wait for slow control \
                         units. It was used without: a unit that answers too late counts as silent, and \
                         never as one without codes",
                        Command::Adapter(command).line().text()
                    ));
                }
                other => other?,
            }
        }
        self.long_wait = true;
        Ok(())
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
        let mut said = lines(&text).filter_map(volts);
        let volts = said.next().ok_or(ElmError::Garbled)?;
        if said.any(|other| other != volts) {
            return Err(ElmError::Voltages);
        }
        match VOLTS.contains(&volts) {
            true => Ok(volts),
            false => Err(ElmError::Voltage),
        }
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
            request: match command {
                Command::Car(request) => request.bytes(),
                Command::Adapter(_) => Vec::new(),
            },
        };
        self.carry(&sent, limit, |link| link.send(&line))
    }

    /// Checks that the line is quiet, sends, and collects the text up to the prompt.
    pub(super) fn carry(
        &mut self,
        sent: &Sent,
        limit: Duration,
        send: impl FnOnce(&mut T) -> std::io::Result<()>,
    ) -> Result<String, ElmError> {
        if let Some(cause) = &self.lost {
            return Err(ElmError::Dead(cause.clone()));
        }
        self.take_in().inspect_err(|e| self.abandon(e))?;
        let blank = |b: &u8| b.is_ascii_whitespace() || b"\0>".contains(b);
        if sent.reset {
            let waiting = std::mem::take(&mut self.leftover);
            self.keep_before_name(&waiting);
        } else if !self.leftover.iter().all(blank) {
            // The rest of it may still be on its way.
            self.listen(self.timeouts.behind)?;
        }
        self.heard_out = false;
        if !sent.request.is_empty() {
            self.requests = self.requests.saturating_add(1);
        }
        let mut received = Vec::new();
        // A write that failed may have written part of the command.
        let outcome = send(&mut self.transport)
            .map_err(connection)
            .and_then(|()| self.read_reply(sent, limit, &mut received));
        let (reply, rest) = split_reply(&received).unwrap_or((&received, &[]));
        let mut text = String::from_utf8_lossy(reply).into_owned();
        self.leftover = rest.to_vec();
        if sent.reset {
            self.keep_before_name(text.as_bytes());
            outcome.inspect_err(|e| self.abandon(e))?;
            return Ok(text);
        }
        text = words_apart(&text);
        let extended = self.shape.extended;
        if !sent.request.is_empty() {
            self.hear_from(lines(&text).filter_map(|line| sender(line, extended)));
        }
        match outcome.err().or_else(|| self.doubt(sent, &text)) {
            None => Ok(text),
            Some(error) => {
                self.keep(&text, &sent.request, |_| false);
                self.abandon(&error);
                Err(error)
            }
        }
    }

    /// Why a reply leaves the state of the connection unknown, if it does.
    fn doubt(&self, sent: &Sent, text: &str) -> Option<ElmError> {
        // Beside the answer to a setting such a line came from the car, and too late to be dropped.
        let from_car = |line| from_car(line, self.shape.extended);
        if self.settings_lost(sent, text) {
            return Some(ElmError::AdapterReset);
        }
        if sent.request.is_empty() && lines(text).any(from_car) {
            return Some(ElmError::Unexpected);
        }
        // "?" is a clear answer only when nothing else went wrong.
        let said = lines(text).filter_map(failure_line);
        said.filter(ElmError::is_fatal)
            .max_by_key(|e| *e != ElmError::UnknownCommand)
    }

    /// Whether the adapter is back in its power-on state without having said so:
    /// it repeats the command, which "echo off" forbids, or answers without
    /// identifiers, which "headers on" forbids.
    fn settings_lost(&self, sent: &Sent, text: &str) -> bool {
        let echoes = |line| behind_echo(line, sent.text).is_some();
        let echoed = self.echo_off && lines(text).any(echoes);
        let bare = |service: &u8| lines(text).any(|line| headerless(line, *service, &self.shape));
        echoed || sent.request.first().is_some_and(bare)
    }

    /// How much longer a complete line of an unfinished reply earns, if any.
    fn grace(&self, line: &str, limit: Duration) -> Option<Duration> {
        if !refusals(line, &self.shape, PENDING).is_empty() {
            return Some(self.timeouts.pending);
        }
        let (_, bytes) = frame(unprefixed(line), &self.shape).ok()?;
        // a first or following frame of a long reply
        matches!(bytes.first()? >> 4, 1 | 2).then_some(limit)
    }

    /// Collects bytes until a reply and its prompt are among them. A prompt alone is no reply: some
    /// adapters send one more than they should.
    fn read_reply(
        &mut self,
        sent: &Sent,
        limit: Duration,
        received: &mut Vec<u8>,
    ) -> Result<(), ElmError> {
        let started = Instant::now();
        // Every try of one question draws on the same time.
        let used = match sent.request.is_empty() {
            true => Duration::ZERO,
            false => self.question.age(),
        };
        let total = self.timeouts.total.saturating_sub(used);
        let mut deadline = limit.min(total);
        let mut earned = 0;
        loop {
            let left = deadline.checked_sub(started.elapsed());
            let left = left.filter(|left| !left.is_zero());
            let chunk = match left {
                Some(left) => self.transport.receive(left).map_err(connection)?,
                None => None,
            };
            let Some(chunk) = chunk else {
                return Err(match received.contains(&b'>') {
                    true => ElmError::Empty,
                    false => ElmError::Timeout,
                });
            };
            // The adapter may insert zero bytes, which carry no meaning.
            received.extend(chunk.into_iter().filter(|b| *b != 0));
            if split_reply(received).is_some() {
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
                deadline = deadline.max(renewed.min(total));
            }
            if received.len() > MAX_REPLY_BYTES {
                return Err(ElmError::Garbled);
            }
        }
    }
}

fn unsupported(command: AtCommand) -> ElmError {
    ElmError::Unsupported(Command::Adapter(command).line().text().to_owned())
}

/// What was sent, as far as the reply has to be judged by it.
pub(super) struct Sent<'a> {
    pub text: &'a str,
    pub reset: bool,
    /// The bytes of a request to the car; none for an adapter command.
    pub request: Vec<u8>,
}

pub(super) const MAX_REPLY_BYTES: usize = 64 * 1024;

/// The first text that says something and has a prompt behind it, and what came after that.
fn split_reply(received: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut rest = received;
    loop {
        let end = rest.iter().position(|b| *b == b'>')?;
        let (reply, behind) = rest.split_at_checked(end)?;
        rest = behind.get(1..)?;
        if !reply.iter().all(u8::is_ascii_whitespace) {
            return Some((reply, rest));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::guard::Request;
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

    const BODY: CanId = CanId::standard(0x652);

    fn timed(pieces: Vec<(u64, &'static str)>, total: u64) -> Result<Vec<u8>, ElmError> {
        let ms = Duration::from_millis;
        let timeouts = Timeouts {
            car: ms(150),
            pending: ms(200),
            total: ms(total),
            ..TIMEOUTS
        };
        let mut elm = Elm::new(Box::new(Timed(pieces)), timeouts);
        elm.request_from(BODY, &Request::read_identifier(0xF190))
    }

    #[test]
    fn each_pending_reply_starts_the_wait_again_up_to_a_limit() {
        let wait = "652 03 7F 22 78\r";
        let pieces = vec![
            (100, wait),
            (120, wait),
            (120, wait),
            (120, wait),
            (120, "652 04 62 F1 90 41 00 00 00\r>"),
        ];
        assert_eq!(
            timed(pieces.clone(), 2000),
            Ok(vec![0x62, 0xF1, 0x90, 0x41])
        );
        assert_eq!(timed(pieces, 300), Err(ElmError::Timeout));
    }

    /// The pause before a repeat and the wait behind it count as well.
    #[test]
    fn a_repeat_that_would_end_too_late_is_not_sent() {
        let answers = vec![
            (140, "652 03 7F 22 21\r>"),
            (100, "652 04 62 F1 90 41 00 00 00\r>"),
        ];
        assert_eq!(timed(answers.clone(), 450), Err(ElmError::Negative(0x21)));
        assert_eq!(timed(answers, 900), Ok(vec![0x62, 0xF1, 0x90, 0x41]));
    }

    #[test]
    fn a_long_reply_that_still_streams_is_not_cut_off() {
        let frames = vec![
            (100, "652 10 14 62 F1 90 41 42 43\r"),
            (100, "652 21 44 45 46 47 48 49 4A\r"),
            (100, "652 22 4B 4C 4D 4E 4F 50 51\r>"),
        ];
        assert_eq!(timed(frames.clone(), 2000).unwrap().len(), 20);
        assert_eq!(timed(frames, 250), Err(ElmError::Timeout));
        // lines that are no part of a long reply earn no extra time
        let chatter = vec![(100, "7E8 02 43 00 00 00 00 00 00\r"); 3];
        assert_eq!(timed(chatter, 2000), Err(ElmError::Timeout));
    }

    /// Behind an address byte the number of a frame and "please wait" are one byte further on.
    #[test]
    fn with_an_address_a_long_reply_and_a_pending_unit_still_earn_time() {
        let ms = Duration::from_millis;
        let ask = |pieces| {
            let timeouts = Timeouts {
                car: ms(150),
                pending: ms(200),
                total: ms(2000),
                ..TIMEOUTS
            };
            let mut elm = Elm::new(Box::new(Timed(pieces)), timeouts);
            elm.shape.addressed = true;
            elm.request_from(CanId::standard(0x612), &Request::read_identifier(0xF190))
        };
        let frames = vec![
            (100, "612 F1 10 0E 62 F1 90 41 42\r"),
            (100, "612 F1 21 43 44 45 46 47 48\r"),
            (100, "612 F1 22 49 4A 4B 00 00 00\r>"),
        ];
        assert_eq!(ask(frames).unwrap().len(), 14);
        let wait = "612 F1 03 7F 22 78 00 00 00\r";
        let pieces = vec![
            (100, wait),
            (120, wait),
            (120, "612 F1 04 62 F1 90 41 00 00\r>"),
        ];
        assert_eq!(ask(pieces), Ok(vec![0x62, 0xF1, 0x90, 0x41]));
    }

    #[test]
    fn a_pending_unit_gets_more_than_the_longest_gap_seen() {
        assert!(TIMEOUTS.pending >= Duration::from_secs(10));
    }
}
