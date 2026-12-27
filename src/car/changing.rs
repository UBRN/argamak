//! Unlocking one control unit and giving one of its zones a new value. Only a session on a link that
//! takes changes has these functions, so a real car cannot be reached from here.

use super::change_request::ChangeRequest;
use super::error::ElmError;
use super::module::Session;
use super::seed_key::answer;
use crate::link::ChangeTransport;

impl Session<'_, dyn ChangeTransport> {
    /// Opens the extended session and answers the seed with the unit's coding key. One attempt: a
    /// unit counts wrong answers and locks itself.
    pub fn unlock(&mut self, coding_key: u16) -> Result<(), ElmError> {
        let unlocked = self.answer_seed(coding_key);
        self.or_abandon(unlocked)
    }

    fn answer_seed(&mut self, coding_key: u16) -> Result<(), ElmError> {
        self.elm.begin();
        self.enter_extended()?;
        let reply = self.elm.change(self.rx, &ChangeRequest::seed())?;
        let seed = reply
            .get(2..)
            .and_then(|seed| <[u8; 4]>::try_from(seed).ok());
        let seed = seed.ok_or(ElmError::Truncated)?;
        let request = ChangeRequest::answer(answer(seed, coding_key));
        self.elm.change(self.rx, &request).map(drop)
    }

    /// Why nothing more can be asked here, once the connection is uncertain.
    pub fn lost(&self) -> Option<&str> {
        self.elm.lost()
    }

    /// Sends a new value, once.
    pub fn write(&mut self, value: &ChangeRequest) -> Result<(), ElmError> {
        let written = self.elm.change(self.rx, value).map(drop);
        self.or_abandon(written)
    }

    /// After anything but a clear answer nobody knows what the unit did. Then nothing more is sent
    /// here, not even the request to leave the session: the unit leaves it by itself.
    fn or_abandon(&mut self, answer: Result<(), ElmError>) -> Result<(), ElmError> {
        answer.inspect_err(|e| {
            if !matches!(e, ElmError::Negative(_)) {
                self.elm.abandon(e);
            }
        })
    }
}
