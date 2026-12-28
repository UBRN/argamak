//! When a list of fault codes is believed: two separate readings gave the same one. Bytes that are lost, a
//! late answer or two lines that ran together change a list, and an empty list looks like good news. A code
//! that only one reading had is not dropped: it is given apart, and the list then counts as not known.
//!
//! Two equal readings rule out chance only. Whether every unit answered, the length, the count, the sender
//! and the status bits are checked for each reading as well.

use super::codes::{ModuleCode, decode_codes, decode_module_codes};
use super::error::ElmError;
use super::guard::{FAULT_MASK, Request};
use super::module::{Session, Unread};
use super::question::MOST_SENDS;
use super::reply::is_filler;
use super::stray::Stray;
use crate::knowledge::CanId;
use crate::link::Transport;
use std::time::Duration;

/// How often one list is asked for at most, whatever the reasons. The third time is only for two readings
/// that differ.
pub const MOST_READINGS: usize = 3;
/// A safety module is never asked a third time. Reading one has upset it in rare cases, and the first
/// contact mostly did it; that a second one is harmless is not proven.
pub const MOST_OF_SAFETY: usize = 2;

/// The time between two readings of a list. It is spent listening, so that an answer to the first that
/// comes late is noticed and not taken for the second.
pub const BETWEEN_READINGS: Duration = Duration::from_secs(2);

/// The readings of one list of one unit, and what else it said.
pub struct Readings<C> {
    /// What each gave, or why it gave none.
    lists: Vec<Result<Vec<C>, String>>,
    /// Codes that the unit said and that are in none of these lists.
    others: Vec<C>,
    /// Entries that name one fault in more than one state within one answer. No other answer settles that.
    torn: Vec<C>,
    /// It said something else that cannot be read whole.
    unclear: bool,
    /// How often the list was asked for. What failed before that is no reading.
    sent: usize,
}

/// What they say together.
pub struct Judged<C> {
    pub codes: Vec<C>,
    /// Codes that came, but not in two readings.
    pub seen_once: Vec<C>,
    /// Why the list is not known to be whole. It names no code. `None` when it is whole.
    pub reason: Option<String>,
}

/// One entry of a list.
pub trait Entry: PartialEq + Clone {
    /// Every entry of one whole answer.
    fn all_in(message: &[u8]) -> Result<Vec<Self>, ElmError>;

    /// The entries that can be read of an answer that is not whole or contradicts itself.
    fn readable(message: &[u8]) -> Vec<Self>;

    /// Whether it is given to a person.
    fn is_shown(&self) -> bool {
        true
    }

    /// Whether both are the same fault, in whatever state.
    fn same_fault(&self, other: &Self) -> bool {
        self == other
    }
}

/// A code of the standard lists: two bytes, behind the service and their count.
impl Entry for String {
    fn all_in(message: &[u8]) -> Result<Vec<String>, ElmError> {
        decode_codes(message)
    }

    fn readable(message: &[u8]) -> Vec<String> {
        let [service @ (0x43 | 0x47 | 0x4A), count, codes @ ..] = message else {
            return Vec::new();
        };
        // Without a length nobody knows where the filler begins, but no code is counted there.
        let codes = codes.as_chunks::<2>().0.iter().take(usize::from(*count));
        let codes = codes.filter(|code| !is_filler(&code[..]));
        let each = codes.filter_map(|[high, low]| decode_codes(&[*service, 1, *high, *low]).ok());
        each.flatten().collect()
    }
}

/// Four bytes with its state, behind the service and the states that the module can report.
impl Entry for ModuleCode {
    fn all_in(message: &[u8]) -> Result<Vec<ModuleCode>, ElmError> {
        decode_module_codes(message).map(|(_, codes)| codes)
    }

    fn readable(message: &[u8]) -> Vec<ModuleCode> {
        let parts = message.split_at_checked(3);
        let Some((head, codes)) = parts.filter(|_| message.starts_with(&[0x59, 0x02])) else {
            return Vec::new();
        };
        let codes = codes.as_chunks::<4>().0.iter();
        // No state looks like filler, but bytes that moved up in front of it do.
        let codes = codes.filter(|[.., state]| !is_filler(&[*state]));
        let each = codes.filter_map(|code| Self::all_in(&[head, &code[..]].concat()).ok());
        each.flatten().collect()
    }

    fn is_shown(&self) -> bool {
        self.active || self.stored
    }

    fn same_fault(&self, other: &ModuleCode) -> bool {
        self.bytes == other.bytes
    }
}

/// The entries of one answer that name a fault which stands there in another state as well.
fn in_two_states<C: Entry>(codes: &[C]) -> Vec<C> {
    let differs = |a: &&C| codes.iter().any(|b| a.same_fault(b) && *a != b);
    codes.iter().filter(differs).cloned().collect()
}

impl<C: Entry> Readings<C> {
    /// `strays` are those that may be this list of this unit.
    pub fn new(
        unit: CanId,
        answers: Vec<Result<Vec<u8>, String>>,
        sent: usize,
        strays: &[&Stray],
    ) -> Readings<C> {
        let (mut others, mut unclear) = (Vec::new(), false);
        let (mut lists, mut whole, mut torn) = (Vec::new(), Vec::new(), Vec::new());
        for answer in answers {
            lists.push(answer.and_then(|message| {
                let codes = C::all_in(&message).map_err(|e| {
                    others.extend(C::readable(&message));
                    unclear = true;
                    e.to_string()
                })?;
                whole.push(message);
                let both = in_two_states(&codes);
                let shown = |code: &C| code.is_shown() || both.contains(code);
                let codes = codes.into_iter().filter(shown).collect();
                torn.extend(both);
                Ok(codes)
            }));
        }
        for stray in strays {
            // Damage that may as well have been the same list is no evidence against it.
            if whole.iter().any(|list| stray.may_be_left_of(unit, list)) {
                continue;
            }
            match stray.whole().map(C::all_in) {
                Some(Ok(codes)) => {
                    torn.extend(in_two_states(&codes));
                    others.extend(codes);
                }
                _ => {
                    others.extend(C::readable(stray.sure()));
                    unclear = true;
                }
            }
        }
        others.retain(|code| code.is_shown() || torn.contains(code));
        Readings {
            lists,
            others,
            torn,
            unclear,
            sent,
        }
    }

    fn whole(&self) -> impl Iterator<Item = &Vec<C>> {
        self.lists.iter().flatten()
    }

    /// The list that two readings have in common.
    fn agreed(&self) -> Option<&[C]> {
        let times = |list: &[C], code: &C| list.iter().filter(|one| *one == code).count();
        let same = |a: &[C], b: &[C]| {
            a.len() == b.len() && a.iter().all(|code| times(a, code) == times(b, code))
        };
        let mut pairs = self
            .whole()
            .enumerate()
            .flat_map(|(at, a)| self.whole().skip(at.saturating_add(1)).map(move |b| (a, b)));
        pairs.find(|(a, b)| same(a, b)).map(|(_, b)| &b[..])
    }

    /// Whether two readings gave the same codes, each of them equally often.
    pub fn settled(&self) -> bool {
        self.agreed().is_some()
    }

    /// How many entries that list has. Two faults can have the same code, and then it stands there twice.
    pub fn length(&self) -> Option<usize> {
        self.agreed().map(<[C]>::len)
    }

    /// Whether one more reading could settle it: that takes one good list to compare with.
    pub fn wants_more(&self) -> bool {
        !self.settled() && self.whole().next().is_some()
    }

    pub fn judged(&self) -> Judged<C> {
        // With its status: a status that came once is not known either.
        let times = |code: &C| self.whole().filter(|list| list.contains(code)).count();
        let (mut codes, mut seen_once) = (Vec::new(), Vec::new());
        for code in self.whole().flatten().chain(&self.others) {
            let into = match times(code) {
                0 | 1 => &mut seen_once,
                _ => &mut codes,
            };
            if !into.contains(code) {
                into.push(code.clone());
            }
        }
        if self.settled() {
            // Its fault is known, and which of the states counts too.
            let known = |one: &C| codes.iter().any(|code: &C| code.same_fault(one));
            seen_once.retain(|one: &C| self.torn.contains(one) || !known(one));
        }
        let readings = self.sent;
        let failed = self.lists.iter().rev().find_map(|list| list.as_ref().err());
        let reason = match (self.settled(), self.whole().count()) {
            (true, _) => {
                let in_one = |code: &&C| times(code) > 0 && !self.torn.contains(code);
                let all: Vec<&C> = codes
                    .iter()
                    .chain(seen_once.iter().filter(in_one))
                    .collect();
                let has = |list: &Vec<C>, code: &C| list.iter().any(|one| one.same_fault(code));
                let has_all = self
                    .whole()
                    .any(|list| all.iter().all(|code| has(list, code)));
                let has_all = match has_all {
                    true => format!("only one of {readings} readings has all codes"),
                    false => format!("one of {readings} readings has other codes"),
                };
                let in_none = seen_once.iter().any(|code| times(code) == 0);
                let reasons = [
                    seen_once
                        .iter()
                        .any(|code| in_one(&code))
                        .then_some(has_all),
                    (in_none || self.unclear)
                        .then(|| "it also sent something that does not fit its readings".into()),
                ];
                let reasons: Vec<String> = reasons.into_iter().flatten().collect();
                (!reasons.is_empty()).then(|| reasons.join("; "))
            }
            (_, 0) => failed.cloned(),
            (_, 1) => {
                let failed = failed.map(|why| format!(": {why}")).unwrap_or_default();
                let gave = match readings {
                    1 => "the only reading".into(),
                    _ => format!("only one of {readings} readings"),
                };
                Some(format!(
                    "{gave} gave a list, and two have to be the same{failed}"
                ))
            }
            _ => Some(format!("no two of {readings} readings are the same")),
        };
        Judged {
            codes,
            seen_once,
            reason,
        }
    }
}

/// The list of one module after all its readings.
pub struct ModuleList {
    pub judged: Judged<ModuleCode>,
    pub readings: usize,
    /// How many codes are neither active nor stored, and left out.
    pub left_out: usize,
    /// Why there is not even one list to look at.
    pub failed: Option<Unread>,
}

type Raw = Result<Vec<u8>, Unread>;

fn readings(raw: &[Raw], strays: &[&Stray], unit: CanId) -> Readings<ModuleCode> {
    let answers = raw.iter().cloned();
    let answers = answers.map(|one| one.map_err(|unread| unread.reason));
    Readings::new(unit, answers.collect(), sent(raw), strays)
}

/// Judges the readings of the list of the module that answers as `unit`, and what else it said.
pub fn module_list(raw: &[Raw], strays: &[Stray], unit: CanId) -> ModuleList {
    let request = Request::module_codes();
    let strays: Vec<&Stray> = strays.iter().filter(|s| s.may_be(&request, unit)).collect();
    let mut judged = readings(raw, &strays, unit).judged();
    // What a list says about itself, in every reading of it and in one that came at another time.
    let lists = || {
        let others = strays.iter().filter_map(|stray| stray.whole());
        let all = raw.iter().flatten().map(|message| &message[..]);
        all.chain(others)
            .filter_map(|message| decode_module_codes(message).ok())
    };
    let mut reasons: Vec<String> = judged.reason.into_iter().collect();
    let cannot_say = lists().find(|(reported, _)| reported & FAULT_MASK != FAULT_MASK);
    if let Some((reported, _)) = cannot_say {
        reasons.push(format!(
            "the module reports status bits {reported:02X} only, so it cannot say whether codes \
             are active (01) and stored (08)"
        ));
    }
    let doubtful = |codes: &[ModuleCode]| codes.iter().filter(|code| code.doubtful).count();
    if let Some((reported, codes)) = lists().find(|(_, codes)| doubtful(codes) > 0) {
        reasons.push(format!(
            "the module gave codes whose status has bits it says it does not report \
             ({reported:02X}), so it is not known whether they are active or stored: {}",
            doubtful(&codes)
        ));
    }
    if lists().any(|(_, codes)| !in_two_states(&codes).is_empty()) {
        reasons.push(
            "the module gave a code with more than one state in one answer, so its state is not known"
                .into(),
        );
    }
    judged.reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    let left_out = |(_, codes): (u8, Vec<ModuleCode>)| {
        let torn = in_two_states(&codes);
        let shown = |code: &ModuleCode| code.is_shown() || code.doubtful || torn.contains(code);
        let out = |code: &&ModuleCode| !shown(code);
        codes.iter().filter(out).count()
    };
    let unread = raw.iter().map(|one| match one {
        Ok(message) => decode_module_codes(message).err().map(Unread::from),
        Err(unread) => Some(unread.clone()),
    });
    let unread: Option<Vec<Unread>> = unread.collect();
    ModuleList {
        readings: sent(raw),
        left_out: lists().map(left_out).max().unwrap_or_default(),
        failed: unread
            .and_then(|unread| unread.into_iter().next())
            .filter(|_| judged.seen_once.is_empty()),
        judged,
    }
}

/// How many of these went out at all.
fn sent(raw: &[Raw]) -> usize {
    let unsent = |one: &&Raw| matches!(one, Err(unread) if unread.error.is_none());
    raw.len().saturating_sub(raw.iter().filter(unsent).count())
}

impl<T: Transport + ?Sized> Session<'_, T> {
    /// Reads the list of fault codes of this module, each time as [`BETWEEN_READINGS`] says. A second
    /// reading follows only a reply: silence, a refusal or an error of the bus is the result.
    pub fn read_codes(&mut self) -> Vec<Raw> {
        let request = Request::module_codes();
        let mut left = match self.is_safety() {
            true => MOST_OF_SAFETY,
            false => MOST_READINGS,
        };
        let mut raw = Vec::new();
        while left > 0 && (raw.is_empty() || self.may_read_again(&raw)) {
            if !raw.is_empty()
                && let Err(e) = self.elm.listen(BETWEEN_READINGS)
            {
                // Something came, or the link broke: what there is has to do.
                raw.push(Err(Unread {
                    reason: e.to_string(),
                    error: None,
                }));
                break;
            }
            // Whatever makes one reading ask again counts too.
            self.elm.most_sends = u8::try_from(left).unwrap_or(MOST_SENDS);
            raw.push(self.request(&request).1);
            left = left.saturating_sub(usize::from(self.elm.question.sends).max(1));
        }
        self.elm.most_sends = MOST_SENDS;
        raw
    }

    fn may_read_again(&self, raw: &[Raw]) -> bool {
        if raw.len() > 1 {
            return readings(raw, &[], self.rx).wants_more();
        }
        let replied = |unread: &Unread| match &unread.error {
            // "Busy" asks to be asked again. Of a safety module it is a refusal like any other.
            Some(ElmError::Negative(super::reply::BUSY) | ElmError::Contradicted) => {
                !self.is_safety()
            }
            // What is left of a damaged reply may be a refusal, or "please wait", and a safety module is not
            // asked again after one. Only a list that has begun, and nothing beside it, is neither.
            Some(e) => e.is_damage() && (!self.is_safety() || self.elm.question.begun),
            None => false,
        };
        raw.iter()
            .all(|one| one.as_ref().map_or_else(replied, |_| true))
    }
}
