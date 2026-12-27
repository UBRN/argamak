//! The extended session of a module: when it is asked for, how it is kept, and what is known about it. A
//! person has to allow it for the module, and a safety module never gets it.

use super::error::ElmError;
use super::guard::Request;
use super::module::Session;
use crate::link::Transport;
use std::time::Duration;

/// Requests for the extended session on one connection: the first, and two
/// more for a module that fell back to the default one.
const SESSION_REQUESTS: u8 = 3;

/// A module leaves the extended session after five seconds without a request.
/// Renew it with a second to spare.
const SESSION_LIMIT: Duration = Duration::from_secs(4);

impl<T: Transport + ?Sized> Session<'_, T> {
    /// The only place that asks for the extended session, whatever the reason. A plain refusal is certain.
    /// After anything else nobody knows which session the module is in, and nothing more is sent.
    pub(super) fn enter_extended(&mut self) -> Result<(), ElmError> {
        if !self.config.may_extend(self.module) {
            return Err(ElmError::NotAllowed);
        }
        let before = self.elm.requests();
        let answer = self.ask(&Request::extended_session()).map(drop);
        match &answer {
            Ok(()) => self.extended = true,
            Err(ElmError::Negative(_)) => {}
            Err(e) => {
                self.elm.abandon(e);
                // Only when it was sent at all.
                if self.elm.requests() > before {
                    let unsure = format!(
                        "it is not known whether the module is in the extended session: {e}. It leaves that \
                         by itself after about five seconds"
                    );
                    self.notes.push(unsure.clone());
                    self.unsure = Some(unsure);
                }
            }
        }
        answer
    }

    /// Opens the extended session again if the module may have left it.
    pub(super) fn keep_session(&mut self) -> Result<(), String> {
        if !self.extended || self.heard.elapsed() < SESSION_LIMIT {
            return Ok(());
        }
        let kept = self.enter_extended();
        kept.map_err(|e| format!("the extended session could not be kept: {e}"))
    }

    /// Whether a refusal is one the extended session may lift, and that may be opened.
    pub(super) fn extended_may_help(&self, reply: &Result<Vec<u8>, ElmError>) -> bool {
        if !self.config.may_extend(self.module) {
            return false;
        }
        match reply {
            Err(ElmError::Negative(0x22 | 0x31 | 0x33)) => self.session_requests == 0,
            // "not in this session": also from a module that fell back.
            Err(ElmError::Negative(0x7E | 0x7F)) => {
                let fell_back = self.extended && self.session_requests < SESSION_REQUESTS;
                self.session_requests == 0 || fell_back
            }
            _ => false,
        }
    }

    /// Asks for the extended session. True when the module is in it.
    pub(super) fn open_extended(&mut self) -> bool {
        self.session_requests = self.session_requests.saturating_add(1);
        if self.extended {
            self.notes
                .push("the module left the extended session; it was asked for again".into());
        }
        match self.enter_extended() {
            Ok(()) => {
                self.stopped = self.keep_session().err();
                self.stopped.is_none()
            }
            Err(e) => {
                self.stopped.clone_from(&self.unsure);
                if self.unsure.is_none() {
                    self.notes
                        .push(format!("the extended session was not opened: {e}"));
                }
                false
            }
        }
    }
}
