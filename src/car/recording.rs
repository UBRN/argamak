//! The conversation with an adapter in a file, both ways and with times, so that a try at a car can be
//! looked at later and turned into a test. What may say whose car it is does not get into the file: see
//! `cover.rs`.
//!
//! A reply is written once it is whole, because only then can it be judged. A line for the adapter is
//! written before it is sent, so that the file also tells what the last one was.

use super::config::Config;
use super::cover::Cover;
use super::error::CONNECTION_LOST;
use crate::common::{Source, clean, new_private_file};
use crate::link::{Line, Target, Transport};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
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
    /// The folder that has its name.
    folder: PathBuf,
    started: Instant,
    /// Why the file is not whole.
    failed: Option<String>,
}

fn folder_of(path: &Path) -> PathBuf {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    folder.unwrap_or(Path::new(".")).to_owned()
}

impl Log {
    /// A file that cannot be written must not get in the way of reading the car. It is said at the end.
    fn write(&mut self, text: &str) {
        if self.failed.is_none() {
            let written = self.file.write_all(text.as_bytes());
            self.failed = written.err().map(|e| e.to_string());
        }
    }

    /// Waits until the disk has it, and its name in the folder. A folder on another computer may not be able to say so.
    fn keep(&mut self) {
        if self.failed.is_none() {
            let kept = self.file.sync_all();
            let kept = kept
                .and_then(|()| File::open(&self.folder)?.sync_all())
                .err();
            let kept = kept.filter(|e| e.kind() != io::ErrorKind::Unsupported);
            self.failed = kept.map(|e| format!("it did not get to the disk: {e}"));
        }
    }

    fn line(&mut self, at: Duration, text: &str) {
        self.write(&format!("{:>7} {text}\n", at.as_millis()));
    }
}

impl Recording {
    /// Makes the file. One that is there already is left alone.
    pub fn create(path: &Path, config: &Config) -> Result<Recording, String> {
        let file = new_private_file(path, "recording")?;
        let mut log = Log {
            file,
            folder: folder_of(path),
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

    /// Whether the file is whole, and on the disk.
    pub fn finish(&self) -> Result<(), String> {
        let mut log = self.log();
        log.keep();
        match &log.failed {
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

    fn remark(&mut self, what: &str) {
        self.write_problem(what);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn into(file: File, folder: &Path) -> Recording {
        let log = Log {
            file,
            folder: folder.to_owned(),
            started: Instant::now(),
            failed: None,
        };
        let profile = crate::knowledge::load("generic-obd").unwrap();
        Recording {
            log: Arc::new(Mutex::new(log)),
            cover: Cover::new(&profile),
        }
    }

    /// The system takes a text long before it is on the disk, and may only then find that it does not fit.
    #[test]
    fn a_recording_that_does_not_get_to_the_disk_is_not_whole() {
        // It takes everything and keeps nothing.
        let here = Path::new(".");
        let nowhere = OpenOptions::new().write(true).open("/dev/null").unwrap();
        let nowhere = into(nowhere, here);
        nowhere.note("something");
        let error = nowhere.finish().unwrap_err();
        assert!(error.contains("not whole"), "{error}");

        // What went wrong first is what is said.
        let read_only = into(File::open("/dev/null").unwrap(), here);
        read_only.note("something");
        let first = read_only.log().failed.clone().unwrap();
        assert!(read_only.finish().unwrap_err().contains(&first));
    }

    /// A file whose name does not get to the disk is not found again.
    #[test]
    fn the_name_of_a_recording_has_to_get_to_the_disk_too() {
        let folder = tempfile::tempdir().unwrap();
        let file = || File::create(folder.path().join("talk.txt")).unwrap();
        assert_eq!(into(file(), folder.path()).finish(), Ok(()));
        let gone = into(file(), &folder.path().join("gone"));
        assert!(gone.finish().is_err_and(|e| e.contains("not whole")));
        assert_eq!(folder_of(Path::new("talk.txt")), Path::new("."));
    }
}
