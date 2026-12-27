//! What control units say out of turn: a late answer, a second one, or a damaged one. It is never taken for
//! an answer, and it is never dropped without a word, since it may contradict what was believed before.

use super::guard::Request;
use super::remains::Remains;
use super::reply::{answers, may_answer};
use crate::knowledge::CanId;

/// Something a control unit said that was not taken as its answer.
#[derive(Clone, Debug)]
pub struct Stray {
    seen: Remains,
    /// The request that was being answered; empty when nothing was due.
    during: Vec<u8>,
}

impl Stray {
    pub(super) fn new(seen: Remains, during: &[u8]) -> Stray {
        let during = during.to_vec();
        Stray { seen, during }
    }

    /// As far as it can be read. Empty when nothing of it can.
    pub fn message(&self) -> &[u8] {
        &self.seen.message
    }

    /// What of it is known to stand in its place.
    pub fn sure(&self) -> &[u8] {
        self.message().get(..self.seen.sure).unwrap_or_default()
    }

    /// The message when nothing of it is missing.
    pub fn whole(&self) -> Option<&[u8]> {
        self.seen.whole.then_some(&self.seen.message[..])
    }

    /// Who said it, where that came whole.
    pub fn from(&self) -> Option<CanId> {
        self.seen.from
    }

    /// Whether it may be what this unit says to this request. While that was due, a line that lost its
    /// beginning was most likely that too.
    pub fn may_be(&self, request: &Request, unit: CanId) -> bool {
        let sent = request.bytes();
        let due = self.during == sent;
        let says = match self.message() {
            [] => due || self.during.is_empty(),
            message if may_answer(&sent, message) => true,
            // Even when it looks like another list: the service may be lost, and this the first byte of a code.
            _ => due && !self.seen.whole,
        };
        self.seen.from.is_none_or(|from| from == unit) && says
    }

    /// Whether it may be no more than this answer of this unit, of which something was lost on the way.
    /// Of what came when nothing was due, and shows nothing, nobody can say that.
    pub(super) fn may_be_left_of(&self, unit: CanId, message: &[u8]) -> bool {
        let unknown = self.during.is_empty() && self.message().is_empty();
        !unknown && self.seen.may_be_left_of(unit, message)
    }
}

/// Whether the unit answered a request once more when that was over. Nobody knows then which of the two
/// answers is right. An answer without its sender may be of any unit.
pub fn answered_again(strays: &[Stray], request: &Request, unit: CanId) -> bool {
    let sent = request.bytes();
    let again = |stray: &Stray| {
        let from = stray.seen.from.is_none_or(|from| from == unit);
        from && stray.during != sent && answers(&sent, stray.message())
    };
    strays.iter().any(again)
}
