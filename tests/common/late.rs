//! A simulated car on a slow link. Time passes on it only as somebody waits, so nothing here sleeps, and
//! what comes three seconds late is still three seconds late.

use argamak::common::Source;
use argamak::link::sim::Simulator;
use argamak::link::{Line, Transport};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Lists of the engine unit: no stored, pending or permanent code, and one stored code.
pub const NONE: &str = "7E8 02 43 00 00 00 00 00 00";
pub const NONE_PENDING: &str = "7E8 02 47 00 00 00 00 00 00";
pub const NONE_PERMANENT: &str = "7E8 02 4A 00 00 00 00 00 00";
pub const P0171: &str = "7E8 04 43 01 01 71 00 00 00";
/// The request for the list of one module.
pub const LIST: &str = "190209";

/// The whole text up to the prompt, as [`Late::answer`] needs it.
pub fn end(text: &str) -> String {
    format!("{text}\r\r>")
}

/// What was sent, and when.
pub type Times = Arc<Mutex<Vec<(Duration, String)>>>;

pub struct Late {
    car: Box<Simulator>,
    now: Duration,
    /// What is on its way, and when it is there.
    coming: Vec<(Duration, Vec<u8>)>,
    /// Another answer to a command the nth time it is sent.
    answers: Vec<(String, usize, String)>,
    /// What comes so long after the answer to a command that is sent the nth time.
    behind: Vec<(String, usize, Duration, String)>,
    sent: Times,
}

impl Late {
    pub fn new(car: Box<Simulator>) -> Late {
        Late {
            car,
            now: Duration::ZERO,
            coming: Vec::new(),
            answers: Vec::new(),
            behind: Vec::new(),
            sent: Times::default(),
        }
    }

    /// Answers `command` with exactly this text the nth time.
    pub fn answer(mut self, command: &str, nth: usize, text: &str) -> Late {
        self.answers.push((command.into(), nth, text.into()));
        self
    }

    /// Sends this text so many milliseconds after the nth answer to `command`.
    pub fn behind(mut self, command: &str, nth: usize, late: u64, text: &str) -> Late {
        let late = Duration::from_millis(late);
        self.behind.push((command.into(), nth, late, text.into()));
        self
    }

    /// Goes on with the list of another link, for several connections of one command.
    pub fn log_into(mut self, sent: &Times) -> Late {
        self.sent = Arc::clone(sent);
        self
    }

    pub fn sent(&self) -> Times {
        Arc::clone(&self.sent)
    }

    fn deliver(&mut self, after: Duration, text: Vec<u8>) {
        self.coming.push((self.now + after, text));
        self.coming.sort_by_key(|(at, _)| *at);
    }
}

impl Transport for Late {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        let command = line.text();
        self.sent.lock().unwrap().push((self.now, command.into()));
        let nth = count(&self.sent, command);
        self.car.send(line)?;
        let mut text = Vec::new();
        while let Some(piece) = self.car.receive(Duration::ZERO)? {
            text.extend(piece);
        }
        let own = self
            .answers
            .iter()
            .find(|(c, n, _)| c == command && *n == nth);
        let text = own.map_or(text, |(_, _, own)| own.clone().into_bytes());
        // An adapter that was told to wait long listens a second longer for other units.
        let answer = match command.starts_with("AT") {
            true => Duration::ZERO,
            false => Duration::from_secs(1),
        };
        self.deliver(answer, text);
        let behind = self
            .behind
            .iter()
            .filter(|(c, n, ..)| c == command && *n == nth);
        for (_, _, late, text) in behind.cloned().collect::<Vec<_>>() {
            self.deliver(answer + late, text.into_bytes());
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let due = self.now + timeout;
        match self.coming.first() {
            Some((at, _)) if *at <= due => {
                self.now = self.now.max(*at);
                Ok(Some(self.coming.remove(0).1))
            }
            _ => {
                self.now = due;
                Ok(None)
            }
        }
    }

    fn source(&self) -> Source {
        self.car.source()
    }
}

/// How often a command was sent.
pub fn count(sent: &Times, command: &str) -> usize {
    let sent = sent.lock().unwrap();
    sent.iter().filter(|(_, line)| line == command).count()
}

/// When a command was sent, each time.
pub fn when(sent: &Times, command: &str) -> Vec<Duration> {
    let sent = sent.lock().unwrap();
    let times = sent.iter().filter(|(_, line)| line == command);
    times.map(|(at, _)| *at).collect()
}
