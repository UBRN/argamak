//! Unlocking one control unit and giving one of its zones a new value. Only a session on a link that
//! takes changes has these functions, so a real car cannot be reached from here.

use super::change_request::ChangeRequest;
use super::error::ElmError;
use super::guard::Request;
use super::module::Session;
use super::seed_key::answer;
use crate::link::ChangeTransport;

impl Session<'_, dyn ChangeTransport> {
    /// Opens the extended session and answers the seed with the unit's coding key. One attempt: a
    /// unit counts wrong answers and locks itself.
    pub fn unlock(&mut self, coding_key: u16) -> Result<(), ElmError> {
        self.ask(&Request::extended_session())?;
        self.extended = true;
        let reply = self.elm.change(self.rx, &ChangeRequest::seed())?;
        let seed = reply
            .get(2..)
            .and_then(|seed| <[u8; 4]>::try_from(seed).ok());
        let seed = seed.ok_or(ElmError::Truncated)?;
        let request = ChangeRequest::answer(answer(seed, coding_key));
        self.elm.change(self.rx, &request).map(drop)
    }

    /// Sends a new value, once.
    pub fn write(&mut self, value: &ChangeRequest) -> Result<(), ElmError> {
        self.elm.change(self.rx, value).map(drop)
    }
}
