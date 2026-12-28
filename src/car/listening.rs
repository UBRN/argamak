//! What comes from the adapter without being taken as an answer: how it is listened for, and how it is kept.
//! Nothing that arrived is dropped without a look, also when the connection goes.

use super::command::digits;
use super::elm::{Elm, MAX_REPLY_BYTES, behind_echo, connection, volts};
use super::error::{ElmError, failure_line, words_apart};
use super::frames::lines;
use super::remains::remains;
use super::stray::Stray;
use crate::common::Instant;
use crate::knowledge::CanId;
use crate::link::Transport;
use std::time::Duration;

/// Bytes as text in which a prompt ends a line.
fn plain(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace(['>', '\0'], "\r")
}

impl<T: Transport + ?Sized> Elm<T> {
    /// Keeps what a text says that is not believed, so that no answer of a unit gets lost without a word.
    /// `during` is the request it came for, empty when nothing was due. `taken` tells whose words were
    /// taken as an answer.
    pub(super) fn keep(&mut self, text: &str, during: &[u8], taken: impl Fn(CanId) -> bool) {
        let echo = digits(during);
        let text = lines(text).map(|line| behind_echo(line, &echo).unwrap_or(line));
        // What an adapter says is no damage. Its yes may have run together with the line of a unit.
        let text = text.filter(|line| volts(line).is_none());
        let text = text.collect::<Vec<_>>().join("\r");
        let text = text.replace("OK", "\rOK\r");
        for seen in remains(&text, &self.shape) {
            if seen.from.is_some_and(&taken) {
                continue;
            }
            self.hear_from(seen.from);
            if self.named || !seen.message.is_empty() {
                self.memory.add_stray(Stray::new(seen, during));
            }
        }
    }

    /// Notes who is there.
    pub(super) fn hear_from(&mut self, units: impl IntoIterator<Item = CanId>) {
        for unit in units {
            self.heard_from.insert(unit);
            // Another module that is heard late in the conversation with one need not answer the whole car.
            let is_missed = |own: CanId| own != unit && unit.is_obd_answer();
            if self.module.is_none_or(is_missed) {
                self.memory.add_unit(unit);
            }
        }
    }

    /// Keeps what came around a reset, up to the name of the adapter. It does not end the connection: a reset
    /// gives a known state, whatever was before it.
    pub(super) fn keep_before_name(&mut self, bytes: &[u8]) {
        let text = plain(bytes);
        let before = lines(&text).filter_map(|line| line.split("ELM327").next());
        let before: Vec<&str> = before.collect();
        self.keep(&words_apart(&before.join("\r")), &[], |_| false);
    }

    /// Listens for so long although nothing is due, also on a connection that was given up. Whatever comes
    /// was an answer that is not known to belong to anything, and ends the connection.
    pub fn listen(&mut self, time: Duration) -> Result<(), ElmError> {
        self.heard_out |= time >= self.timeouts.behind;
        let lost = self.lost.clone().map(ElmError::Dead);
        let started = Instant::now();
        let mut end = Ok(());
        while let Some(left) = time.checked_sub(started.elapsed()).filter(|t| !t.is_zero()) {
            match self.transport.receive(left) {
                Ok(Some(bytes)) if self.leftover.len() <= MAX_REPLY_BYTES => {
                    self.leftover.extend(bytes);
                }
                Ok(_) => break,
                Err(e) => {
                    end = Err(connection(e));
                    break;
                }
            }
        }
        let heard = std::mem::take(&mut self.leftover);
        let silent = self.expect_silence(&heard);
        if let Err(e) = &end {
            self.ended.get_or_insert_with(|| e.clone());
        }
        silent.and(end).inspect_err(|e| self.abandon(e))?;
        lost.map_or(Ok(()), Err)
    }

    /// Listens once more behind the last answer of a conversation. Every connection ends with it at the
    /// latest when it goes; who judges what came has to call it before.
    ///
    /// Gives what went wrong in it, unless something had before. What a unit says there is told by the
    /// memory; of anything else nobody knows which of the last answers it is about.
    pub fn end(&mut self) -> Option<String> {
        // Listening may have found it already, before a request that was not sent then.
        let known = self.heard_out && self.leftover.is_empty();
        let good = known || self.lost.is_none();
        if !known && self.listen(self.timeouts.behind).is_err() {
            // The connection is given up with it, and what came is kept for whoever asks.
        }
        let ended = self.ended.take().filter(|_| good);
        ended.map(|e| format!("behind the last answer: {e}"))
    }

    /// Checks that these bytes, which nothing asked for, mean nothing: blank space and a bare prompt.
    fn expect_silence(&mut self, bytes: &[u8]) -> Result<(), ElmError> {
        let text = words_apart(&plain(bytes));
        if lines(&text).next().is_none() {
            return Ok(());
        }
        // "?" is the answer to a command, and there was none.
        let (answers, said): (Vec<_>, Vec<_>) = lines(&text)
            .filter_map(failure_line)
            .partition(|e| *e == ElmError::UnknownCommand);
        let said = said.into_iter().max_by_key(ElmError::is_fatal);
        let before = self.memory.heard().strays.len();
        self.keep(&text, &[], |_| false);
        let of_unit = self.memory.heard().strays.len() > before;
        self.ended = said
            .clone()
            .or_else(|| (!of_unit || !answers.is_empty()).then_some(ElmError::Unexpected));
        // The others are answers to a request, and none was sent.
        let error = said.filter(ElmError::is_fatal);
        let error = error.unwrap_or(ElmError::Unexpected);
        self.abandon(&error);
        Err(error)
    }

    /// Takes in everything that has arrived since the last prompt, without waiting.
    pub(super) fn take_in(&mut self) -> Result<(), ElmError> {
        while self.leftover.len() <= MAX_REPLY_BYTES {
            match self.transport.receive(Duration::ZERO).map_err(connection)? {
                Some(chunk) if !chunk.is_empty() => self.leftover.extend(chunk),
                _ => return Ok(()),
            }
        }
        Err(ElmError::Unexpected)
    }
}

/// The one place where a connection goes, whatever ended it. What it still has to say is heard and kept
/// first. A link may be used for another conversation, so it has to know when this one went wrong.
impl<T: Transport + ?Sized> Drop for Elm<T> {
    fn drop(&mut self) {
        // After a mistake in the program nothing is worth waiting for.
        if !std::thread::panicking() {
            self.end();
        }
        if let Some(cause) = &self.lost {
            self.transport.give_up(cause);
        }
    }
}
