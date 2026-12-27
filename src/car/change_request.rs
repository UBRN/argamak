//! Requests that change something in a control unit. They are a type of their own: they do not pass
//! the guard, become a [`ChangeLine`], and only a link that takes changes can carry one. That is
//! the simulator. This is the only place that makes a [`ChangeLine`].

use super::command::digits;
use crate::common::ZoneId;
use crate::link::ChangeLine;

/// The most bytes a zone may have to fit into one frame together with the request.
pub const LONGEST_ZONE: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRequest(Vec<u8>);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a zone of {0} bytes does not fit into one frame, and longer ones cannot be sent yet")]
pub struct TooLong(pub usize);

impl ChangeRequest {
    /// Asks for the seed of the coding access.
    pub fn seed() -> ChangeRequest {
        ChangeRequest(vec![0x27, 0x03])
    }

    /// Answers the seed.
    pub fn answer(answer: [u8; 4]) -> ChangeRequest {
        ChangeRequest([&[0x27, 0x04], &answer[..]].concat())
    }

    /// Gives a zone a new value.
    pub fn write(zone: ZoneId, bytes: &[u8]) -> Result<ChangeRequest, TooLong> {
        if bytes.is_empty() || bytes.len() > LONGEST_ZONE {
            return Err(TooLong(bytes.len()));
        }
        let request = [&[0x2E], &zone.to_be_bytes()[..], bytes].concat();
        Ok(ChangeRequest(request))
    }

    pub(super) fn service(&self) -> u8 {
        self.0.first().copied().unwrap_or_default()
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(super) fn line(&self) -> ChangeLine {
        ChangeLine::new(digits(&self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::guard::Request;
    use super::*;

    #[test]
    fn no_change_passes_the_guard() {
        let write = ChangeRequest::write(0x2327, &[0x01]).unwrap();
        for change in [ChangeRequest::seed(), ChangeRequest::answer([1; 4]), write] {
            assert!(Request::new(change.bytes()).is_err(), "{change:?}");
        }
    }

    #[test]
    fn only_what_fits_into_one_frame_is_written() {
        let longest = ChangeRequest::write(0x2327, &[1, 2, 3, 4]).unwrap();
        assert_eq!(longest.line().text(), "2E232701020304");
        assert_eq!(ChangeRequest::write(0x2327, &[0; 5]), Err(TooLong(5)));
        assert_eq!(ChangeRequest::write(0x2327, &[]), Err(TooLong(0)));
    }
}
