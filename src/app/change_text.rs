//! Plans and changes as text for a terminal.

use super::text::notes;
use crate::change::{Applied, NewCodes, OpenChange, PlanView, Restored, SnapshotView};
use crate::common::{Source, clean};
use serde::Serialize;

/// The snapshots of the store.
#[derive(Serialize)]
pub struct Snapshots {
    pub source: Source,
    pub snapshots: Vec<SnapshotView>,
    /// Names of snapshots that are there and cannot be used.
    pub damaged: Vec<String>,
}

/// How `recover` ended.
#[derive(Serialize)]
pub struct Settled {
    pub source: Source,
    /// "nothing open", or the state of the change that was open.
    pub state: &'static str,
    pub zone: Option<String>,
    pub text: String,
    #[serde(flatten)]
    pub codes: NewCodes,
    pub notes: Vec<String>,
}

fn change(out: &mut String, plan: &PlanView) {
    say!(
        out,
        "zone {}, {}: {} -> {}\nbytes: {} -> {}",
        plan.zone,
        clean(&plan.setting),
        clean(&plan.old_choice),
        clean(&plan.new_choice),
        plan.old_bytes,
        plan.new_bytes
    );
    say!(
        out,
        "the {} session of {} is opened for this; it changes nothing by itself and ends by itself",
        plan.session,
        clean(&plan.module)
    );
}

/// What a person has to know before typing the phrase.
pub fn before(plan: &PlanView) -> String {
    let mut out = format!(
        "source: {}\nmodule: {}\n",
        plan.source.word(),
        clean(&plan.module)
    );
    change(&mut out, plan);
    say!(out, "the plan expires at {}", plan.expires);
    out
}

pub fn plan(plan: &PlanView) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}\n",
        plan.source.word(),
        clean(&plan.profile),
        clean(&plan.module)
    );
    change(&mut out, plan);
    say!(
        out,
        "nothing was changed. To change it, a person runs this in a terminal before {}:\n  \
         argamak apply {}",
        plan.expires,
        plan.plan
    );
    notes(&mut out, &plan.notes);
    (out, true)
}

fn result(out: &mut String, done: &Applied) {
    say!(out, "zone {}: {}\n{}", done.zone, done.state, done.text);
}

pub fn applied(done: &Applied) -> (String, bool) {
    let mut out = format!(
        "source: {}\nmodule: {}\n",
        done.source.word(),
        clean(&done.module)
    );
    result(&mut out, done);
    notes(&mut out, &done.notes);
    (out, done.codes.are_known())
}

/// The differences, before a person decides on each.
pub fn differences(found: &Restored) -> String {
    let mut out = format!(
        "source: {}\nmodule: {}, compared with snapshot {}\n",
        found.source.word(),
        clean(&found.module),
        found.snapshot
    );
    if found.plans.is_empty() {
        out.push_str("no zone has to be put back\n");
    }
    for plan in &found.plans {
        say!(
            out,
            "zone {}: {} -> {}",
            plan.zone,
            plan.old_bytes,
            plan.new_bytes
        );
    }
    for left in &found.not_planned {
        say!(
            out,
            "zone {} also differs and stays: {}",
            left.zone,
            left.reason
        );
    }
    out
}

pub fn restored(found: &Restored) -> (String, bool) {
    let mut out = differences(found);
    for done in &found.applied {
        result(&mut out, done);
    }
    if let Some(reason) = &found.stopped {
        say!(out, "STOPPED: {reason}");
    }
    notes(&mut out, &found.notes);
    let known = found.applied.iter().all(|done| done.codes.are_known());
    (out, found.stopped.is_none() && known)
}

pub fn snapshots(list: &Snapshots) -> (String, bool) {
    let mut out = format!("source: {}\n", list.source.word());
    for name in &list.damaged {
        say!(out, "{}  CANNOT BE USED: no good copy is left", clean(name));
    }
    if list.snapshots.is_empty() && list.damaged.is_empty() {
        out.push_str("no snapshots yet; planning a change takes the first one\n");
    }
    for one in &list.snapshots {
        let original = match one.original {
            true => ", the original: before the first change",
            false => "",
        };
        let module = clean(&one.module);
        say!(out, "{}  {module}, {}{original}", one.snapshot, one.taken);
    }
    if !list.snapshots.is_empty() {
        out.push_str("to compare a unit with one of them and put it back: argamak restore NAME\n");
    }
    (out, true)
}

pub fn open_change(open: &OpenChange) -> String {
    format!(
        "source: {}\nmodule: {}\nzone {}, {}: {} -> {}, planned at {}\nThis change was started and \
         its end was never recorded. The unit is read to find out which value it holds; nothing is \
         written to it.",
        open.source.word(),
        clean(&open.module),
        open.zone,
        clean(&open.setting),
        clean(&open.old_choice),
        clean(&open.new_choice),
        open.planned
    )
}

pub fn settled(done: &Settled) -> (String, bool) {
    let mut out = format!("source: {}\n{}\n", done.source.word(), done.text);
    notes(&mut out, &done.notes);
    (out, done.codes.are_known())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flag becomes the exit status, which a program may be the only thing to look at.
    #[test]
    fn a_change_whose_codes_are_not_known_is_not_complete() {
        for reason in [None, Some("refused".to_owned())] {
            let known = reason.is_none();
            let codes = NewCodes {
                fault_codes_unknown: reason,
                ..NewCodes::default()
            };
            let done = Applied {
                source: Source::Simulator,
                plan: "p".into(),
                module: "bsi".into(),
                zone: "2327".into(),
                state: "verified",
                text: String::new(),
                codes: codes.clone(),
                snapshot: "s".into(),
                notes: Vec::new(),
            };
            assert_eq!(applied(&done).1, known);
            let found = Restored {
                source: Source::Simulator,
                snapshot: "s".into(),
                module: "bsi".into(),
                plans: Vec::new(),
                not_planned: Vec::new(),
                applied: vec![done],
                stopped: None,
                notes: Vec::new(),
            };
            assert_eq!(restored(&found).1, known);
            let end = Settled {
                source: Source::Simulator,
                state: "verified",
                zone: None,
                text: String::new(),
                codes,
                notes: Vec::new(),
            };
            assert_eq!(settled(&end).1, known);
        }
    }
}
