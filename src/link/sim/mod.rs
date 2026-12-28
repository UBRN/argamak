//! A simulated car behind a simulated ELM327. It reads and writes adapter text, the same way a real
//! adapter does, and shares no code with the request side. Everything it returns is invented.
//!
//! Standard OBD-II: the engine unit at 7E8 with one stored code (P0171) and no mass air flow
//! sensor. Two PSA units with settings that can be changed: the body computer at 752/652 and the
//! multimedia unit at 764/664, which identifies itself as an RCC. The brakes (6AD), the airbag (744)
//! and the steering (6B5) give fault codes only. Three modules on 29-bit identifiers give
//! identification only.
//!
//! Behind the identifier 6F1 are made-up units of the BMW and MINI kind (`bmw.rs`).
//!
//! The body computer also has zones that show the awkward cases: B001 answers only in the extended
//! session, B002 says "response pending" first, B003 always refuses and B004 never answers.

mod adapter;
mod bmw;
mod car;
mod memory;
mod psa;

use super::{ChangeLine, ChangeTransport, Line, Transport};
use crate::common::{Source, sleep};
use adapter::Adapter;
use car::Car;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Small pieces, as a slow serial link delivers them.
const CHUNK: usize = 5;

#[derive(Default)]
pub struct Simulator {
    adapter: Adapter,
    car: Car,
    output: VecDeque<Vec<u8>>,
    log: Arc<Mutex<Vec<String>>>,
    faults: Faults,
    wait: Duration,
}

/// How a test makes the car or the adapter misbehave.
#[derive(Default)]
struct Faults {
    scripted: HashMap<String, String>,
    once: HashMap<String, VecDeque<String>>,
    hanging: Vec<String>,
    broken_write: Option<String>,
    slow: Option<(String, Duration)>,
}

impl Simulator {
    pub fn new() -> Simulator {
        Simulator::default()
    }

    /// A car that keeps changed settings in this file, so that the next start finds them.
    pub fn with_memory(file: Option<PathBuf>) -> Result<Simulator, String> {
        Ok(Simulator {
            car: Car::with_memory(file)?,
            ..Simulator::default()
        })
    }

    /// The same car standing still with its engine off.
    pub fn parked(mut self) -> Simulator {
        self.car.engine_off = true;
        self
    }

    /// Misbehave: answer `command` (as written, such as "010C") with `reply`.
    pub fn answer(&mut self, command: &str, reply: &str) {
        self.faults.scripted.insert(command.into(), reply.into());
    }

    /// Misbehave: answer `command` with `reply` the first time only. A second call is about the second
    /// time, and so on.
    pub fn answer_first(&mut self, command: &str, reply: &str) {
        let replies = self.faults.once.entry(command.into()).or_default();
        replies.push_back(reply.into());
    }

    /// Misbehave: never answer `command`. The car still does what it says.
    pub fn hang(&mut self, command: &str) {
        self.faults.hanging.push(command.into());
    }

    /// Misbehave: the write of `command` fails part way.
    pub fn break_write(&mut self, command: &str) {
        self.faults.broken_write = Some(command.into());
    }

    /// Misbehave: take `delay` before answering `command`, the first time.
    pub fn slow(&mut self, command: &str, delay: Duration) {
        self.faults.slow = Some((command.into(), delay));
    }

    /// Writes the log into a list of the caller's, so that several connections share one.
    pub fn log_into(&mut self, log: Arc<Mutex<Vec<String>>>) {
        self.log = log;
    }

    /// Everything that was written to the adapter.
    pub fn log(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.log)
    }

    /// One line as the adapter receives it, without its end.
    pub(super) fn line(&mut self, command: &str) -> io::Result<()> {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(command.to_owned());
        if self.faults.broken_write.as_deref() == Some(command) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "write failed"));
        }
        if let Some((_, delay)) = self.faults.slow.take_if(|(slow, _)| slow == command) {
            self.wait = delay;
        }
        let echo = if self.adapter.echo_off {
            String::new()
        } else {
            format!("{command}\r")
        };
        let reply = self.respond(command)?;
        if !self.faults.hanging.iter().any(|h| h == command) {
            self.deliver(&format!("{echo}{reply}\r\r>"));
        }
        Ok(())
    }

    fn respond(&mut self, command: &str) -> io::Result<String> {
        let once = self.faults.once.get_mut(command);
        if let Some(reply) = once.and_then(VecDeque::pop_front) {
            return Ok(reply);
        }
        if let Some(reply) = self.faults.scripted.get(command) {
            return Ok(reply.clone());
        }
        match command.strip_prefix("AT") {
            Some(setting) => Ok(self.adapter.set(setting).into()),
            None => self.car.ask(&self.adapter, command),
        }
    }

    fn deliver(&mut self, text: &str) {
        let chunks = text.as_bytes().chunks(CHUNK);
        self.output.extend(chunks.map(<[u8]>::to_vec));
    }
}

impl Transport for Simulator {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.line(line.text())
    }

    fn receive(&mut self, _timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        sleep(std::mem::take(&mut self.wait));
        // Nothing is ever on its way later, so an empty queue is a timeout.
        Ok(self.output.pop_front())
    }

    fn source(&self) -> Source {
        Source::Simulator
    }
}

impl ChangeTransport for Simulator {
    fn send_change(&mut self, line: &ChangeLine) -> io::Result<()> {
        self.line(line.text())
    }
}
