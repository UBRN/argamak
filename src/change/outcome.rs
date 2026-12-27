//! What is known after a change was started: what was sent, what the unit holds now, and what a person can do next.

use super::refusal::zone_list;
use super::{FaultList, LinkLost, VaultError, closing_phrase};
use crate::common::ZoneId;
use crate::store::{ChangeState, FaultCode, Plan};
use std::collections::BTreeSet;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    UnlockRefused {
        code: u8,
    },
    UnlockUnanswered,
    Refused {
        code: u8,
    },
    Unanswered,
    Accepted,
    /// Recover sends nothing and does not know how far the earlier run came.
    Earlier,
}

/// What the changed zone holds, by reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    Old,
    New,
    Neither,
    NotRead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub zone: ZoneId,
    /// Snapshot with every zone as it was right before the change.
    pub snapshot: String,
    pub sent: Sent,
    pub holds: Holds,
    /// Other zones that differ from the snapshot and should not.
    pub changed: Vec<ZoneId>,
    /// Other zones that differ and are known to change by themselves.
    pub volatile: Vec<ZoneId>,
    /// Other zones that differ and that a person accepted as they are.
    pub accepted: Vec<ZoneId>,
    /// The fault codes from before the change.
    pub had: FaultList,
    /// Whether the unit was asked for them after it.
    pub compared: bool,
    /// Fault codes that the unit did not have in the snapshot. Empty only when it is known that there are none; `None`
    /// when nothing is known.
    pub new_faults: Option<Vec<FaultCode>>,
    /// Codes that it gave and that may be new: two readings did not have them, or there is no list from before.
    pub maybe_new: Vec<FaultCode>,
    /// Why there may be more new codes than those.
    pub faults_unknown: Option<String>,
    /// The connection broke before everything was compared.
    pub lost: Option<LinkLost>,
    /// The snapshot could not be loaded, so no other zone was compared. The change then stays open.
    pub no_snapshot: Option<VaultError>,
    /// Zones that are known now and that the snapshot does not have, as when it was taken without definitions.
    pub not_compared: usize,
    /// The state could not be recorded as it should be.
    pub unrecorded: Option<VaultError>,
    /// It did reach one copy of the journal, so the change is not open any more.
    pub in_one_copy: bool,
}

impl Outcome {
    /// Nothing is known yet.
    pub(super) fn new(change: &Plan, sent: Sent, had: FaultList) -> Self {
        Self {
            zone: change.zone,
            snapshot: change.snapshot.clone(),
            sent,
            holds: Holds::NotRead,
            changed: vec![],
            volatile: vec![],
            accepted: vec![],
            had,
            compared: false,
            new_faults: None,
            maybe_new: vec![],
            faults_unknown: None,
            lost: None,
            no_snapshot: None,
            not_compared: 0,
            unrecorded: None,
            in_one_copy: false,
        }
    }

    /// Finds the fault codes that the unit did not have before the change.
    pub(super) fn compare_faults(&mut self, now: &FaultList) {
        self.compared = true;
        let mut reasons = Vec::new();
        let (new, maybe) = match self.had.note() {
            None => {
                let new: BTreeSet<_> = now.codes.difference(&self.had.codes).copied().collect();
                let known = &self.had.codes | &new;
                (new, now.seen_once.difference(&known).copied().collect())
            }
            // Where no code is, none is new.
            Some(_) if now.codes.is_empty() && now.doubt.is_none() => Default::default(),
            Some(note) => {
                reasons.push(format!("before the change, {note}"));
                (BTreeSet::new(), now.seen())
            }
        };
        reasons.extend(now.doubt.clone());
        // That there is no new one is good news, which only a whole list can give.
        let whole = reasons.is_empty() && now.lost.is_none() && self.lost.is_none();
        self.new_faults = (whole || !new.is_empty()).then(|| new.into_iter().collect());
        self.maybe_new = maybe.into_iter().collect();
        self.faults_unknown = (!reasons.is_empty()).then(|| reasons.join("; "));
    }

    /// Takes in what the unit has said about its fault codes by the end, `now`: more can come after they were compared,
    /// while the unit is closed.
    pub(super) fn hear_faults(&mut self, now: &FaultList) {
        if self.compared {
            self.compare_faults(now);
            return;
        }
        // Nobody asked for them after the change, so only what is not known from before says something.
        let late = now.seen();
        let late: Vec<_> = late.difference(&self.had.seen()).copied().collect();
        if !late.is_empty() {
            self.maybe_new = late;
            self.faults_unknown = self.faults_unknown.take().or_else(|| now.doubt.clone());
        }
    }

    /// The state the readings prove. The unit's own answer does not count: only what it holds does.
    pub fn state(&self) -> ChangeState {
        match self.holds {
            _ if self.lost.is_some() || self.no_snapshot.is_some() => ChangeState::Unknown,
            Holds::Old => ChangeState::NotChanged,
            Holds::New if self.changed.is_empty() => ChangeState::Verified,
            Holds::New | Holds::Neither | Holds::NotRead => ChangeState::Unknown,
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.say_sent(f)?;
        self.say_held(f)?;
        self.say_others(f)?;
        f.write_str(&self.about_faults())?;
        if let Some(error) = &self.unrecorded
            && self.in_one_copy
        {
            return write!(
                f,
                " This is recorded in one copy of the journal only ({error}). The change is not open any more. Solve \
                 that; the next command then repairs the other copy."
            );
        }
        if let Some(error) = &self.unrecorded {
            return write!(
                f,
                " This could not be recorded ({error}), so the change is still open. Solve that, then run recover."
            );
        }
        match self.state() {
            ChangeState::Verified => write!(
                f,
                " The change is verified: the new value is stored and was read back. The car may act on it only after the \
                 unit has restarted: switch the ignition off, lock the car and wait a few minutes. Undo can plan the way \
                 back; counters and history in the unit cannot be undone."
            ),
            ChangeState::NotChanged => write!(f, " The setting was not changed."),
            ChangeState::Intended | ChangeState::Unknown | ChangeState::ClosedUnknown => {
                self.say_next_steps(f)
            }
        }
    }
}

impl Outcome {
    fn say_sent(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.sent {
            Sent::UnlockRefused { code } => write!(
                f,
                "The unit refused to unlock ({}); the new value was not sent. ",
                refusal_code(code)
            ),
            Sent::UnlockUnanswered => write!(
                f,
                "The connection was lost while unlocking; the new value was not sent. "
            ),
            Sent::Refused { code } => write!(
                f,
                "The unit refused the new value ({}). ",
                refusal_code(code)
            ),
            Sent::Unanswered => write!(
                f,
                "The connection was lost while sending the new value; the unit may or may not have stored it. "
            ),
            Sent::Accepted => write!(f, "The unit accepted the new value. "),
            Sent::Earlier => Ok(()),
        }
    }

    fn say_held(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let zone = self.zone;
        match self.holds {
            Holds::Old => write!(f, "Zone {zone:04X} holds the old value."),
            Holds::New => write!(f, "Zone {zone:04X} holds the new value."),
            Holds::Neither => write!(
                f,
                "Zone {zone:04X} holds neither the old nor the new value."
            ),
            Holds::NotRead => write!(f, "Zone {zone:04X} could not be read back."),
        }
    }

    fn say_others(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.changed.is_empty() {
            write!(
                f,
                " Unexpected change in {}. Once no change is open, restore from snapshot {} shows it and plans the way \
                 back where that is allowed.",
                zone_list(&self.changed),
                self.snapshot
            )?;
        }
        if !self.accepted.is_empty() {
            write!(
                f,
                " Also different, and accepted by a person: {}. Undo does not put that back; restore from snapshot {} \
                 shows it.",
                zone_list(&self.accepted),
                self.snapshot
            )?;
        }
        if !self.volatile.is_empty() {
            write!(
                f,
                " Also different, which is normal because it changes by itself: {}. Nothing puts that back.",
                zone_list(&self.volatile)
            )?;
        }
        if self.not_compared > 0 {
            write!(
                f,
                " Zones that the snapshot does not have, so they were not compared: {}.",
                self.not_compared
            )?;
        }
        Ok(())
    }

    /// What is known about the fault codes, as sentences with a space before each.
    pub(super) fn about_faults(&self) -> String {
        let mut said = Vec::new();
        if let Some(lost) = &self.lost {
            said.push(format!("Not everything was compared: {lost}."));
        }
        if let Some(error) = &self.no_snapshot {
            said.push(format!(
                "The other zones and the fault codes could not be compared, because the store failed: {error}."
            ));
        } else if let Some(reason) = self.faults_unknown.as_ref().filter(|_| self.lost.is_none()) {
            said.push(format!(
                "The fault codes could not be compared for certain: {reason}. Read them again before anything else is \
                 changed."
            ));
        } else if let Some(note) = self.had.note() {
            said.push(format!("Before the change, {note}."));
        }
        let new = self.new_faults.as_deref();
        if new.is_some_and(<[_]>::is_empty) {
            said.push("No new fault codes.".into());
        }
        let new = new.unwrap_or_default();
        for (words, codes) in [
            ("New fault codes", new),
            ("Fault codes that may be new", &self.maybe_new),
        ] {
            if !codes.is_empty() {
                let codes: Vec<String> = codes.iter().map(ToString::to_string).collect();
                said.push(format!("{words}: {}.", codes.join(", ")));
            }
        }
        if !(new.is_empty() && self.maybe_new.is_empty()) && self.holds == Holds::New {
            said.push(
                "If they come from this change, undo plans the way back to the old value; the unit may keep the codes \
                 in its memory."
                    .into(),
            );
        }
        said.into_iter().map(|one| format!(" {one}")).collect()
    }

    fn say_next_steps(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.no_snapshot.is_some() {
            return write!(
                f,
                " The change stays open; nothing more is written. Put back a good copy of snapshot {}, then run recover. \
                 Only if every copy is lost for good: a person can close the change without proof by typing \"{}\".",
                self.snapshot,
                closing_phrase(self.zone)
            );
        }
        write!(
            f,
            " The outcome is unknown and the change stays open; nothing more is written. Switch the ignition off and on, \
             reconnect, then run recover. The values from before are in snapshot {}.",
            self.snapshot
        )?;
        if self.lost.is_some() {
            return Ok(());
        }
        match self.holds {
            Holds::New => write!(
                f,
                " If you accept the difference in {}, run recover again and name what you accept; undo is possible \
                 after that.",
                zone_list(&self.changed)
            ),
            Holds::Neither | Holds::NotRead => write!(
                f,
                " If recover says the same again, a person can close the change there without proof by typing \"{}\"; \
                 restore can then plan the way back to that snapshot. If that fails too, the unit needs a workshop tool; \
                 take the snapshot along.",
                closing_phrase(self.zone)
            ),
            Holds::Old => Ok(()),
        }
    }
}

/// The unit's reason, with what a person can do about it where the code says enough.
fn refusal_code(code: u8) -> String {
    let words = match code {
        0x22 => {
            "the conditions are not right for it; check that the ignition is on, the engine is off and the car is \
             standing still and not charging"
        }
        0x31 => "it does not take this value, or not together with its other settings",
        0x33 => "it did not give access for changes",
        0x35 => {
            "the key is wrong for this unit; do not try again, because more wrong keys can lock it"
        }
        0x36 => "too many wrong keys, so it is locked; leave the ignition on and wait",
        0x37 => "it is still locked from an earlier attempt; leave the ignition on and wait",
        _ => return format!("code {code:02X}"),
    };
    format!("code {code:02X}: {words}")
}
