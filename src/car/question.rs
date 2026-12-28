//! One question to the car: its request, what each control unit answers, and when the request is sent
//! again. All reasons for that share one limit of tries and of time.
//!
//! A value is taken from one reading when its frames prove that nothing was lost. Otherwise it is asked for
//! once more and compared. A list of fault codes is never settled here: `fault_list.rs` reads it twice.

use super::change_request::ChangeRequest;
use super::command::{Command, digits};
use super::elm::{Elm, Sent, TIMEOUTS};
use super::error::ElmError;
use super::frames::{self, Doubt};
use super::guard::Request;
use super::module::ENGINE;
use super::remains::{Remains, hex, refusals, remains};
use super::reply::{BUSY, is_filler, is_offer, match_reply, may_answer};
use super::sensors::bitmap_has;
use crate::common::{Instant, sleep};
use crate::knowledge::CanId;
use crate::link::{ChangeTransport, Transport};
use std::collections::BTreeMap;
use std::time::Duration;

/// What each control unit answered to one request.
pub type Answers = BTreeMap<CanId, Result<Vec<u8>, ElmError>>;

/// How often the request of one question is sent at most, whatever the reasons.
pub(super) const MOST_SENDS: u8 = 4;

/// What one question has used up.
#[derive(Clone, Copy)]
pub struct Question {
    started: Instant,
    pub(super) sends: u8,
    /// Whether the last reply said "busy", as far as it can be read.
    busy: bool,
    /// Whether the last reply was the beginning of a list of the unit that was asked, and nothing else.
    pub(super) begun: bool,
}

impl Question {
    pub(super) fn new() -> Question {
        Question {
            started: Instant::now(),
            sends: 0,
            busy: false,
            begun: false,
        }
    }

    pub(super) fn age(&self) -> Duration {
        self.started.elapsed()
    }

    /// Whether its limit leaves room to ask once more on a new connection, before that is made.
    pub fn is_open(&self) -> bool {
        self.sends < MOST_SENDS && self.age().saturating_add(TIMEOUTS.car) <= TIMEOUTS.total
    }
}

/// What one unit has answered so far.
struct One {
    answer: Result<Vec<u8>, ElmError>,
    /// Why it has to come once more before it counts.
    open: Option<Open>,
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    /// It was damaged, or the unit was busy.
    Failed,
    /// Its frame alone does not prove that nothing is missing.
    Short,
    /// It is not known who else answers this. Two lines that ran together leave the name of one unit and
    /// the value of the other.
    Alone,
    /// This unit offers the same and is missing, which is what that looks like.
    Without(CanId),
}

type Units = BTreeMap<CanId, One>;

/// The unit says that it did not do it, whatever it says besides.
fn is_busy(one: &One) -> bool {
    matches!(
        one.answer,
        Err(ElmError::Negative(BUSY) | ElmError::Contradicted)
    )
}

impl One {
    /// What two readings of the answer to `sent`, one after the other, say together.
    fn after(self, before: One, sent: &[u8]) -> One {
        let closed = |answer| One { answer, open: None };
        let missing = [before.open, self.open]
            .iter()
            .any(|open| matches!(open, Some(Open::Without(_))));
        match (&before.answer, &self.answer) {
            _ if before.open.is_none() => before,
            _ if is_busy(&before) => self,
            // It said something, and then no.
            (Ok(_), Err(ElmError::Negative(_))) if self.open.is_none() => {
                closed(Err(ElmError::Unsettled))
            }
            // A whole frame settles a value. Not what a unit offers: a value that is not in that list is said
            // not to be there, and nobody asks for it.
            (Ok(first), Ok(second))
                if first != second && (is_offer(sent) || self.open.is_some() && !is_live(sent)) =>
            {
                One {
                    // One of them is wrong, and nobody knows which, until one comes once more.
                    open: self
                        .open
                        .filter(|open| matches!(open, Open::Without(_)))
                        .or(Some(Open::Short)),
                    ..self
                }
            }
            _ if self.open.is_none() => self,
            // Asked once more, and damaged again.
            (Err(_), Err(e)) if e.is_damage() => closed(before.answer),
            (Err(_), _) => self,
            (Ok(_), Err(_)) => before,
            (Ok(first), Ok(second)) if first == second && !missing => closed(self.answer),
            (Ok(_), Ok(_)) => self,
        }
    }
}

/// Whether a request asks for a list of fault codes.
fn is_list(sent: &[u8]) -> bool {
    matches!(sent, [0x03 | 0x07 | 0x0A | 0x19, ..])
}

/// Whether the last entry of a list is what frames are filled with. The list has then lost as many bytes as
/// its frame had filler: no unit gives such a code, or one in such a state.
fn ends_in_filler(sent: &[u8], message: &[u8]) -> bool {
    // A module ends each code with its state, the standard lists end in the code.
    let last = if sent.starts_with(&[0x19]) { 1 } else { 2 };
    let end = message
        .get(4..)
        .and_then(|_| message.len().checked_sub(last));
    let end = end.and_then(|end| message.get(end..));
    end.is_some_and(is_filler)
}

/// A list without any entry says the same whatever its frame has lost: nothing but filler stood behind it.
fn is_empty_list(sent: &[u8], message: &[u8]) -> bool {
    let length = if sent.starts_with(&[0x19]) { 3 } else { 2 };
    is_list(sent) && message.len() == length
}

/// Whether a request asks for a live value, which may be another one each time. What a unit is and what it
/// offers stays the same.
fn is_live(sent: &[u8]) -> bool {
    matches!(sent, [0x01, id, ..] if !id.is_multiple_of(0x20))
}

/// The request for the list that says whether a unit offers this.
fn list_with(sent: &[u8]) -> Option<(Vec<u8>, u8)> {
    let [service @ (0x01 | 0x02 | 0x06 | 0x09), id, rest @ ..] = sent else {
        return None;
    };
    let base = id.checked_sub(1)? & !0x1F;
    Some(([&[*service, base], rest].concat(), *id))
}

impl<T: Transport + ?Sized> Elm<T> {
    /// Sends a request to the whole car. A list of fault codes comes as it was read this one time.
    pub fn request(&mut self, request: &Request) -> Result<Answers, ElmError> {
        self.begin();
        self.ask(None, request, true)
    }

    /// The question that was asked last, to go on with it on another connection.
    pub fn question(&self) -> Question {
        self.question
    }

    /// Sends a request once more within a question that was begun, here or on another connection. `None`
    /// when that has used up its tries or its time.
    pub fn request_again(
        &mut self,
        question: Question,
        request: &Request,
    ) -> Option<Result<Answers, ElmError>> {
        self.question = question;
        self.may_go_on().then(|| self.ask(None, request, true))
    }

    /// The same for a unit that alone may answer.
    pub fn request_from(&mut self, id: CanId, request: &Request) -> Result<Vec<u8>, ElmError> {
        self.begin();
        self.ask_one(id, request, true)
    }

    /// Begins a new question. What is asked until the next one shares its limit.
    pub(super) fn begin(&mut self) {
        self.question = Question::new();
    }

    /// Whether this question may send something once more.
    pub(super) fn may_go_on(&self) -> bool {
        self.may_go_on_after(Duration::ZERO)
    }

    fn may_go_on_after(&self, pause: Duration) -> bool {
        let used = self.question.age().saturating_add(pause);
        let used = used.saturating_add(self.timeouts.car);
        self.lost.is_none() && self.question.sends < self.most_sends && used <= self.timeouts.total
    }

    /// Whether a unit said that it offers what is asked for. `None` when it did not say.
    fn offers(&self, id: CanId, sent: &[u8]) -> Option<bool> {
        let Some((list, wanted)) = list_with(sent) else {
            // Who has answered the first question answers it again.
            return self.memory.offered(id, sent).map(|_| true);
        };
        let base = *list.get(1)?;
        let bits = self.memory.offered(id, &list)?;
        Some(bitmap_has(base, bits, wanted))
    }

    /// Asks one unit within the question that was begun; `again` is false when it may be asked once only.
    pub(super) fn ask_one(
        &mut self,
        id: CanId,
        request: &Request,
        again: bool,
    ) -> Result<Vec<u8>, ElmError> {
        let mut answers = self.ask(Some(id), request, again)?;
        answers.remove(&id).unwrap_or(Err(ElmError::NoData))
    }

    fn ask(
        &mut self,
        only: Option<CanId>,
        request: &Request,
        again: bool,
    ) -> Result<Answers, ElmError> {
        let sent = request.bytes();
        // Fault codes, what was kept with them, test results and the vehicle number can take a unit seconds.
        if matches!(sent[..], [0x02 | 0x03 | 0x06 | 0x07 | 0x09 | 0x0A, ..]) {
            self.wait_longer()?;
        }
        let mut damaged = ElmError::Truncated;
        let mut units = match self.once(only, request) {
            Ok(units) => units,
            Err(e) if e.is_damage() => {
                damaged = e;
                Units::new()
            }
            Err(e) => return Err(e),
        };
        // Of the answer to a session command only the yes counts.
        let once = !again || is_list(&sent) || sent.starts_with(&[0x10]);
        let mut pauses = self.timeouts.busy.into_iter();
        while !once && (units.is_empty() || units.values().any(|one| one.open.is_some())) {
            let pause = match self.question.busy {
                true => pauses.next().unwrap_or_default(),
                false => Duration::ZERO,
            };
            if !self.may_go_on_after(pause) {
                break;
            }
            sleep(pause);
            match self.once(only, request) {
                Ok(now) => units = both(units, now, &sent),
                Err(e) if e.is_fatal() => return Err(e),
                // The first answers stay, each with what was wrong with it.
                Err(_) if units.values().any(is_busy) => {}
                Err(_) => break,
            }
        }
        if units.is_empty() {
            return Err(damaged);
        }
        let answer = |(id, one): (CanId, One)| match one {
            One {
                answer: Ok(_),
                open: Some(Open::Without(other)),
            } => (id, Err(ElmError::Without(other))),
            One {
                answer: Ok(_),
                open: Some(Open::Short),
            } if !once => (id, Err(ElmError::Unsettled)),
            One { answer, .. } => (id, answer),
        };
        let answers: Answers = units.into_iter().map(answer).collect();
        if only.is_none() && is_offer(&sent) {
            for (id, answer) in &answers {
                let bits = answer
                    .as_ref()
                    .ok()
                    .and_then(|answer| answer.get(sent.len()..));
                let bits = bits.and_then(|bits| <[u8; 4]>::try_from(bits).ok());
                if let Some(bits) = bits {
                    self.memory.add_offer(*id, &sent, bits);
                }
            }
        }
        Ok(answers)
    }

    /// Sends a request this one time.
    fn once(&mut self, only: Option<CanId>, request: &Request) -> Result<Units, ElmError> {
        let sent = request.bytes();
        if !sent.starts_with(&[0x10]) {
            self.question.sends = self.question.sends.saturating_add(1);
        }
        let text = self.exchange(&Command::Car(request), self.timeouts.car)?;
        self.question.busy = !refusals(&text, self.shape.extended, BUSY).is_empty();
        if self.question.busy {
            // A later try can cover it, and in a recording the bytes that say so may be hidden.
            self.transport.remark("a control unit was busy");
        }
        if only.is_some() && is_list(&sent) {
            let seen = remains(&text, &self.shape);
            let begins = |one: &Remains| {
                one.from == only && !one.message.is_empty() && may_answer(&sent, &one.message)
            };
            let refusal = [&[0x7F][..], sent.get(..1).unwrap_or_default()].concat();
            let refused = hex(&text).contains(&digits(&refusal));
            self.question.begun = !refused && !seen.is_empty() && seen.iter().all(begins);
        }
        self.judge(only, &sent, &text)
    }

    /// What each unit answered to `sent`, and whether it is safe to go on.
    fn judge(&mut self, only: Option<CanId>, sent: &[u8], text: &str) -> Result<Units, ElmError> {
        let mut parsed = frames::parse(text, &mut self.shape);
        // An adapter ends every line before its prompt. Without that, more than the line end may be lost.
        if !text.trim_end_matches([' ', '\0']).ends_with(['\r', '\n']) {
            parsed.failure.get_or_insert(ElmError::Truncated);
        }
        let stranger = |from: &CanId| match only {
            Some(id) => *from != id,
            None => !from.is_extended() && !from.is_obd_answer(),
        };
        if parsed.replies.keys().any(stranger) {
            self.keep(text, sent, |_| false);
            self.abandon(&ElmError::Mismatch);
            return Err(ElmError::Mismatch);
        }
        // Two lines can run together, and then one unit is missing and another has its value. That is
        // ruled out when everybody has a line who may have something to say.
        let is_value = list_with(sent).is_some_and(|(_, id)| !id.is_multiple_of(0x20));
        let silent = self.memory.units().into_iter();
        let silent = silent.filter(|id| only.is_none() && !parsed.replies.contains_key(id));
        let silent = silent.map(|id| (id, self.offers(id, sent)));
        // Of a unit that has said nothing on this connection only a value counts that it offered before.
        let silent: Vec<(CanId, Option<bool>)> = silent
            .filter(|(id, offers)| {
                self.heard_from.contains(id) || is_value && *offers == Some(true)
            })
            .collect();
        // Every result says itself when the engine unit gave nothing. That a silent unit takes a whole list
        // of values away from the others would be worse than a list that is wrong once in a long time.
        let mut without = silent.iter().filter(|_| is_value);
        let without = without.find(|(id, offers)| *offers == Some(true) && *id != ENGINE);
        let crowd = match without {
            Some((id, _)) => Some(Open::Without(*id)),
            None if only.is_some() => None,
            None if self.counted && silent.iter().all(|(_, offers)| *offers == Some(false)) => None,
            None => Some(Open::Alone),
        };
        self.counted |= only.is_none() && parsed.failure.is_none();
        let some_wait = is_value
            && !parsed.waiting.is_empty()
            && !parsed
                .replies
                .keys()
                .all(|id| parsed.waiting.contains(&Some(*id)));
        let one = |(id, reply): (CanId, Result<Vec<Vec<u8>>, ElmError>)| {
            let mut answer = reply.and_then(|messages| match_reply(sent, messages));
            let mut doubt = parsed.doubts.get(&id).copied();
            // One unit asked for time and another did not: its line may have run together with the one before.
            if some_wait {
                doubt = doubt.max(Some(Doubt::Short));
            }
            let damaged = |message: &Vec<u8>| match doubt {
                Some(Doubt::Lost) => !is_empty_list(sent, message),
                // Lists are filled evenly in every recorded car, so there is no doubt to give one.
                Some(Doubt::Uneven) => is_list(sent),
                Some(Doubt::Short) => is_list(sent) && ends_in_filler(sent, message),
                None => false,
            };
            let is_damaged = match &answer {
                Ok(message) => damaged(message),
                // What stands behind a refusal and is no filler belongs to another line.
                Err(ElmError::Negative(_)) => doubt == Some(Doubt::Uneven),
                Err(_) => false,
            };
            if is_damaged {
                answer = Err(ElmError::Truncated);
            }
            let open = match &answer {
                Ok(_) if doubt.is_some() && !matches!(crowd, Some(Open::Without(_))) => {
                    Some(Open::Short)
                }
                Ok(_) => crowd,
                Err(ElmError::Negative(BUSY) | ElmError::Contradicted) => Some(Open::Failed),
                Err(e) => e.is_damage().then_some(Open::Failed),
            };
            (id, One { answer, open })
        };
        let units: Units = parsed.replies.into_iter().map(one).collect();
        // A unit that is still busy would answer on top of the next request. Only
        // its own final answer to this request settles that.
        let settled = |id: &Option<CanId>| {
            let answer = id.and_then(|id| units.get(&id)).map(|one| &one.answer);
            matches!(
                answer,
                Some(Ok(_) | Err(ElmError::Negative(_) | ElmError::Contradicted))
            )
        };
        let failed = parsed.failure.is_some();
        let waiting = &parsed.waiting;
        let uncertain = if !waiting.iter().all(settled) || failed && !waiting.is_empty() {
            Some(ElmError::Pending)
        } else {
            // Nor is it safe to go on after a reply that does not fit the request.
            let mut errors = units.values().filter_map(|one| one.answer.as_ref().err());
            errors.find(|e| e.is_fatal()).cloned()
        };
        let taken = |id: CanId| {
            let answer = units.get(&id).map(|one| &one.answer);
            !failed && matches!(answer, Some(Ok(_) | Err(ElmError::Negative(_))))
        };
        self.keep(text, sent, taken);
        // Whatever else is wrong with the reply must not hide that.
        let cause = uncertain.or(parsed.failure);
        if let Some(cause) = cause.as_ref().filter(|e| e.is_fatal()) {
            self.abandon(cause);
        }
        // The unit that was asked said no, and nothing beside that makes it another answer.
        let asked = only.and_then(|id| units.get(&id));
        let refused = asked.is_some_and(|one| matches!(one.answer, Err(ElmError::Negative(_))));
        match cause.filter(|e| failed && (e.is_fatal() || !refused)) {
            Some(cause) => Err(cause),
            None => Ok(units),
        }
    }
}

/// Two readings of one question, one after the other. A unit that is silent the second time keeps what it
/// said the first time.
fn both(mut before: Units, now: Units, sent: &[u8]) -> Units {
    for (id, one) in now {
        let one = match before.remove(&id) {
            Some(first) => one.after(first, sent),
            None => one,
        };
        before.insert(id, one);
    }
    before
}

impl Elm<dyn ChangeTransport> {
    /// Sends one request that changes something, once. It is never repeated, whatever comes back:
    /// after an error that is not a refusal, nobody knows whether the unit did it.
    pub fn change(&mut self, id: CanId, request: &ChangeRequest) -> Result<Vec<u8>, ElmError> {
        self.begin();
        let line = request.line();
        let sent = Sent {
            text: line.text(),
            reset: false,
            request: request.bytes().to_vec(),
        };
        let text = self.carry(&sent, self.timeouts.car, |link| link.send_change(&line))?;
        let mut units = self.judge(Some(id), request.bytes(), &text)?;
        let one = units.remove(&id);
        one.map_or(Err(ElmError::NoData), |one| one.answer)
    }
}
