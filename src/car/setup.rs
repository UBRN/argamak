//! Brings an adapter into a known state: a reset, its name, and the settings the parser relies on.

use super::command::{AtCommand, Command};
use super::elm::{Elm, TIMEOUTS, connection};
use super::error::{ElmError, failure_line};
use super::frames::lines;
use super::memory::Memory;
use crate::common::Instant;
use crate::link::Transport;

/// The name an adapter may be shown with. Everything else it says at reset,
/// which could be anything, is dropped.
fn adapter_name(line: &str) -> Option<String> {
    let named = line.split_once("ELM327 ")?.1.strip_prefix(['v', 'V'])?;
    let version = named.split_whitespace().next()?;
    let digits =
        |part: &str| (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    let number = version.strip_suffix(|c: char| c.is_ascii_lowercase());
    let parts: Vec<&str> = number.unwrap_or(version).split('.').collect();
    let known = matches!(parts.len(), 2 | 3) && parts.into_iter().all(digits);
    known.then(|| format!("ELM327 v{version}"))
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
    if readable && lines(reply).any(|line| line.contains("ELM327")) {
        return Err(ElmError::UnknownVersion);
    }
    let another_name = lines(reply).any(|line| line != "ATZ" && failure_line(line).is_none());
    Err(match readable && another_name {
        true => ElmError::NotElm327,
        false => ElmError::Garbled,
    })
}

impl<T: Transport + ?Sized> Elm<T> {
    /// Resets the adapter, sets the reply format the parser expects and selects
    /// the one protocol. Returns the adapter's own name.
    pub fn start(transport: Box<T>) -> Result<(Elm<T>, String), ElmError> {
        Elm::start_in(transport, &Memory::default())
    }

    /// The same, and `memory` gets what is heard, also when this fails.
    pub fn start_in(transport: Box<T>, memory: &Memory) -> Result<(Elm<T>, String), ElmError> {
        let mut elm = Elm::new(transport, TIMEOUTS);
        elm.memory = memory.clone();
        elm.shape.known = memory.addressed();
        elm.set_up()
    }

    fn set_up(mut self) -> Result<(Elm<T>, String), ElmError> {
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

    fn reset(&mut self) -> Result<String, ElmError> {
        let text = self.exchange(&Command::Adapter(AtCommand::Reset), self.timeouts.reset)?;
        // An adapter that nobody knows must not be used for another conversation either.
        let name = identified(&text).inspect_err(|e| self.abandon(e))?;
        self.named = true;
        Ok(name)
    }

    /// The first reset can be lost, or be answered by what the adapter was still
    /// doing, so a second one is tried after the line has gone quiet.
    fn reset_twice(&mut self) -> Result<String, ElmError> {
        let outcome = match self.reset() {
            Err(
                ElmError::Garbled
                | ElmError::NotElm327
                | ElmError::UnknownVersion
                | ElmError::Empty
                | ElmError::Timeout,
            ) => {
                self.settle()?;
                self.reset()
            }
            first => first,
        };
        outcome.map_err(|e| match e {
            ElmError::Garbled | ElmError::Empty | ElmError::Timeout => ElmError::NoAdapter,
            other => other,
        })
    }

    /// Takes in what still arrives until it is quiet, so that a late answer is not taken for the
    /// answer to the next reset.
    fn settle(&mut self) -> Result<(), ElmError> {
        let started = Instant::now();
        while started.elapsed() < self.timeouts.reset {
            let late = self.transport.receive(self.timeouts.quiet);
            match late.map_err(connection)? {
                Some(late) => self.leftover.extend(late),
                None => {
                    // Only resets were sent so far, and a reset restores a known state.
                    self.lost = None;
                    return Ok(());
                }
            }
        }
        // This is what a person can do something about, not what was wrong with the first answer.
        self.lost = Some(ElmError::Busy.to_string());
        Err(ElmError::Busy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::Source;
    use crate::link::Line;
    use std::collections::VecDeque;
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// An adapter that answers each command with the next list of pieces, each
    /// after its delay.
    struct Scripted {
        answers: VecDeque<Vec<(u64, &'static str)>>,
        sent: Arc<AtomicUsize>,
        coming: VecDeque<(u64, &'static str)>,
    }

    impl Transport for Scripted {
        fn send(&mut self, _: &Line) -> io::Result<()> {
            self.sent.fetch_add(1, Ordering::Relaxed);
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
        counted(answers).0
    }

    /// The same with how many lines were sent.
    fn counted(answers: Vec<Vec<(u64, &'static str)>>) -> (Result<String, ElmError>, usize) {
        let sent = Arc::<AtomicUsize>::default();
        let adapter = Scripted {
            answers: answers.into(),
            sent: Arc::clone(&sent),
            coming: VecDeque::new(),
        };
        let mut timeouts = TIMEOUTS;
        timeouts.reset = Duration::from_millis(200);
        timeouts.quiet = Duration::from_millis(100);
        timeouts.behind = Duration::from_millis(100);
        let elm = Elm::new(Box::new(adapter), timeouts);
        let name = elm.set_up().map(|(_, name)| name);
        (name, sent.load(Ordering::Relaxed))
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

    /// What comes all the time may be the answer to something, and would be taken for that to the reset.
    #[test]
    fn an_adapter_that_does_not_get_quiet_is_not_reset_again() {
        let mut busy = vec![(0, "STOPPED\r\r>")];
        busy.extend([(60, "SEARCHING...\r"); 8]);
        let (name, sent) = counted(vec![busy, vec![BANNER]]);
        assert_eq!(name, Err(ElmError::Busy));
        assert_eq!(sent, 1);
        let what_to_do = ElmError::Busy.to_string();
        assert!(
            what_to_do.contains("unplug") && what_to_do.contains("again"),
            "{what_to_do}"
        );
        // One that gets quiet in time is.
        let late = vec![(0, "STOPPED\r\r>"), (60, "SEARCHING...\r")];
        assert!(set_up(vec![late, vec![BANNER]]).is_ok());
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

    #[test]
    fn other_ways_to_write_the_version_are_understood() {
        for (banner, name) in [
            ("ELM327 V1.5\r\r>", "ELM327 v1.5"),
            ("ELM327 v1.5.1\r\r>", "ELM327 v1.5.1"),
            ("ELM327 v1.4b\r\r>", "ELM327 v1.4b"),
        ] {
            let found = set_up(vec![vec![(0, banner)]]);
            assert_eq!(found.as_deref(), Ok(name));
        }
        // Readable, so the serial speed is not the cause.
        let odd = vec![(0, "ELM327 mini\r\r>")];
        let error = set_up(vec![odd.clone(), odd]).unwrap_err().to_string();
        assert!(
            error.contains("version") && !error.contains("speed"),
            "{error}"
        );
    }
}
