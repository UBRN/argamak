//! The conversation with an adapter in a file, both ways and with times, so that a try at a car can be
//! looked at later and turned into a test. What may say whose car it is does not get into the file: see
//! `cover.rs`.
//!
//! A reply is written once it is whole, because only then can it be judged. A line for the adapter is
//! written before it is sent, so that the file also tells what the last one was.

use super::config::Config;
use super::cover::Cover;
use super::error::CONNECTION_LOST;
use crate::common::{Source, clean};
use crate::link::{Line, Target, Transport};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A new file, and every link whose conversation goes into it.
#[derive(Clone)]
pub struct Recording {
    log: Arc<Mutex<Log>>,
    cover: Cover,
}

struct Log {
    file: File,
    started: Instant,
    /// Why the file is not whole.
    failed: Option<String>,
}

impl Log {
    /// A file that cannot be written must not get in the way of reading the car. It is said at the end.
    fn write(&mut self, text: &str) {
        if self.failed.is_none() {
            let written = self.file.write_all(text.as_bytes());
            self.failed = written.err().map(|e| e.to_string());
        }
    }

    fn line(&mut self, at: Duration, text: &str) {
        self.write(&format!("{:>7} {text}\n", at.as_millis()));
    }
}

impl Recording {
    /// Makes the file. One that is there already is left alone.
    pub fn create(path: &Path, config: &Config) -> Result<Recording, String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path);
        let file = file.map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => format!(
                "{} is there already, and nothing is overwritten; name another file for the recording",
                path.display()
            ),
            _ => format!("cannot make the recording {}: {e}", path.display()),
        })?;
        let mut log = Log {
            file,
            started: Instant::now(),
            failed: None,
        };
        log.write(&format!(
            "# argamak {} recording, connection: {}, profile: {}\n\
             # times in milliseconds; > to the adapter, < from it, ! what went wrong\n\
             # xx is a byte that is left out, because it may say whose car it is or how it is set up\n",
            env!("CARGO_PKG_VERSION"),
            config.target.kind(),
            config.profile.id
        ));
        Ok(Recording {
            log: Arc::new(Mutex::new(log)),
            cover: Cover::new(&config.profile),
        })
    }

    fn log(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds why the adapter could not be opened, without its name.
    pub fn not_opened(&self, target: &Target, reason: &str) {
        self.note(&clean(&format!(
            "not opened: {}",
            target.without_name(reason)
        )));
    }

    fn note(&self, text: &str) {
        self.log().write(&format!("# {text}\n"));
    }

    /// The same link, with everything that goes over it written down.
    pub fn wrap(&self, link: Box<dyn Transport>) -> Box<dyn Transport> {
        self.note("a new connection");
        Box::new(Recorded {
            link,
            recording: self.clone(),
            sent: String::new(),
            pieces: Vec::new(),
        })
    }

    /// Whether the file is whole.
    pub fn finish(&self) -> Result<(), String> {
        match &self.log().failed {
            Some(reason) => Err(format!("the recording is not whole: {reason}")),
            None => Ok(()),
        }
    }
}

struct Recorded {
    link: Box<dyn Transport>,
    recording: Recording,
    /// The last line for the adapter.
    sent: String,
    /// What came since then, line by line, each with the time its last byte came.
    pieces: Vec<(Duration, Vec<u8>)>,
}

impl Recorded {
    fn time(&self) -> Duration {
        self.recording.log().started.elapsed()
    }

    fn hear(&mut self, bytes: &[u8]) {
        let now = self.time();
        // The adapter may put zero bytes in, which carry no meaning.
        for &byte in bytes.iter().filter(|byte| **byte != 0) {
            match self.pieces.last_mut() {
                Some((at, piece)) if !piece.ends_with(b"\r") => {
                    piece.push(byte);
                    *at = now;
                }
                _ => self.pieces.push((now, vec![byte])),
            }
        }
        if bytes.contains(&b'>') {
            self.write_reply();
        }
    }

    fn write_reply(&mut self) {
        let pieces = std::mem::take(&mut self.pieces);
        let texts: Vec<&[u8]> = pieces.iter().map(|(_, piece)| &piece[..]).collect();
        let covered = self.recording.cover.reply(&self.sent, &texts);
        let mut log = self.recording.log();
        for ((at, _), text) in pieces.iter().zip(covered) {
            log.line(*at, &format!("< {text}"));
        }
    }

    fn write_problem(&mut self, what: &str) {
        self.write_reply();
        let now = self.time();
        self.recording.log().line(now, &format!("! {what}"));
    }
}

impl Transport for Recorded {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.write_reply();
        self.sent = line.text().to_owned();
        self.recording.cover.follow(&self.sent);
        let now = self.time();
        self.recording.log().line(now, &format!("> {}", self.sent));
        // The kind only: the whole text could name the port.
        self.link
            .send(line)
            .inspect_err(|e| self.write_problem(&format!("not sent: {}", e.kind())))
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let heard = self.link.receive(timeout);
        match &heard {
            Ok(Some(bytes)) => self.hear(bytes),
            Ok(None) => {}
            Err(e) => self.write_problem(&format!("nothing more can be heard: {}", e.kind())),
        }
        heard
    }

    fn source(&self) -> Source {
        self.link.source()
    }

    fn give_up(&mut self, cause: &str) {
        // What the system says about a broken link could name the port.
        let cause_only = cause.split_once(CONNECTION_LOST).map(|_| CONNECTION_LOST);
        self.write_problem(&format!("given up: {}", cause_only.unwrap_or(cause)));
        self.link.give_up(cause);
    }
}

impl Drop for Recorded {
    fn drop(&mut self) {
        self.write_reply();
    }
}
