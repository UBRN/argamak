//! Results of the change commands, for the command line and for MCP. Nothing here holds the
//! identification of a unit: plans and snapshots do, so they are never shown as they are.

use super::{Outcome, WHOLE_ZONE, phrase};
use crate::common::{Source, ZoneId, hex, utc};
use crate::store::{ChangeState, FaultCode, Listed, Plan};
use serde::Serialize;

pub(super) fn source(simulated: bool) -> Source {
    match simulated {
        true => Source::Simulator,
        false => Source::Vehicle,
    }
}

fn zone(id: ZoneId) -> String {
    format!("{id:04X}")
}

/// A plan as a person has to see it before saying yes.
#[derive(Clone, Debug, Serialize)]
pub struct PlanView {
    pub source: Source,
    /// The name to apply it by.
    pub plan: String,
    pub profile: String,
    pub module: String,
    /// The session the unit is put into for the change.
    pub session: &'static str,
    pub zone: String,
    /// "(whole zone)" when a zone is put back as it was.
    pub setting: String,
    /// For a whole zone, the names of the snapshots that hold the two values.
    pub old_choice: String,
    pub new_choice: String,
    pub old_bytes: String,
    pub new_bytes: String,
    pub snapshot: String,
    pub created: String,
    pub expires: String,
    pub notes: Vec<String>,
    /// What a person must type. Not part of the result for a program: it is asked for at a terminal.
    #[serde(skip)]
    pub phrase: String,
}

impl PlanView {
    pub(super) fn new(name: &str, plan: &Plan, notes: Vec<String>) -> PlanView {
        PlanView {
            source: source(plan.simulated),
            plan: name.to_owned(),
            profile: plan.unit.profile.clone(),
            module: plan.unit.module.clone(),
            session: "extended",
            zone: zone(plan.zone),
            setting: plan.field.clone(),
            old_choice: plan.old_choice.clone(),
            new_choice: plan.new_choice.clone(),
            old_bytes: hex(&plan.old),
            new_bytes: hex(&plan.new),
            snapshot: plan.snapshot.clone(),
            created: utc(plan.created_at),
            expires: utc(plan.expires_at),
            notes,
            phrase: phrase(plan),
        }
    }

    pub fn is_whole_zone(&self) -> bool {
        self.setting == WHOLE_ZONE
    }
}

/// What the list of fault codes after a change says beside the one from before it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct NewCodes {
    /// Codes the unit did not have before. `null` when nothing is known; an empty list means there are none.
    pub new_fault_codes: Option<Vec<String>>,
    /// Codes that may be new: two readings did not have them, or there is no list from before.
    pub maybe_new_fault_codes: Vec<String>,
    /// Why there may be more new codes than those.
    pub fault_codes_unknown: Option<String>,
}

impl NewCodes {
    fn new(outcome: &Outcome) -> NewCodes {
        let words = |codes: &Vec<FaultCode>| codes.iter().map(ToString::to_string).collect();
        NewCodes {
            new_fault_codes: outcome.new_faults.as_ref().map(words),
            maybe_new_fault_codes: words(&outcome.maybe_new),
            fault_codes_unknown: outcome.faults_unknown.clone(),
        }
    }

    pub fn are_known(&self) -> bool {
        self.fault_codes_unknown.is_none()
    }
}

/// A change that was carried out and proven.
#[derive(Clone, Debug, Serialize)]
pub struct Applied {
    pub source: Source,
    pub plan: String,
    pub module: String,
    pub zone: String,
    /// "verified", "not changed" or "unknown".
    pub state: &'static str,
    /// What is known, in words.
    pub text: String,
    #[serde(flatten)]
    pub codes: NewCodes,
    /// Every zone as it was right before the change.
    pub snapshot: String,
    pub notes: Vec<String>,
}

pub(super) fn state_word(state: ChangeState) -> &'static str {
    match state {
        ChangeState::Verified => "verified",
        ChangeState::NotChanged => "not changed",
        ChangeState::Intended | ChangeState::Unknown => "unknown",
        ChangeState::ClosedUnknown => "closed without proof",
    }
}

impl Applied {
    pub(super) fn new(name: &str, plan: &Plan, outcome: &Outcome) -> Applied {
        Applied {
            source: source(plan.simulated),
            plan: name.to_owned(),
            module: plan.unit.module.clone(),
            zone: zone(plan.zone),
            state: state_word(outcome.state()),
            text: outcome.to_string(),
            codes: NewCodes::new(outcome),
            snapshot: outcome.snapshot.clone(),
            notes: Vec::new(),
        }
    }
}

/// A zone that differs from the snapshot and is not put back.
#[derive(Clone, Debug, Serialize)]
pub struct Left {
    pub zone: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Restored {
    pub source: Source,
    pub snapshot: String,
    pub module: String,
    /// One for each zone that differs and may be put back.
    pub plans: Vec<PlanView>,
    pub not_planned: Vec<Left>,
    pub applied: Vec<Applied>,
    /// Why it ended before every plan was applied.
    pub stopped: Option<String>,
    pub notes: Vec<String>,
}

/// One snapshot to choose from.
#[derive(Clone, Debug, Serialize)]
pub struct SnapshotView {
    pub source: Source,
    pub snapshot: String,
    /// Whether it shows the unit as it was before its first change here.
    pub original: bool,
    pub taken: String,
    pub profile: String,
    pub module: String,
}

impl SnapshotView {
    pub(super) fn new(listed: Listed) -> SnapshotView {
        SnapshotView {
            source: source(listed.simulated),
            snapshot: listed.name,
            original: listed.original,
            taken: utc(listed.taken_at),
            profile: listed.profile,
            module: listed.module,
        }
    }
}

/// A change whose end was never recorded.
#[derive(Clone, Debug, Serialize)]
pub struct OpenChange {
    pub source: Source,
    pub module: String,
    pub zone: String,
    pub setting: String,
    pub old_choice: String,
    pub new_choice: String,
    pub planned: String,
    pub snapshot: String,
    #[serde(skip)]
    pub zone_id: ZoneId,
}

impl OpenChange {
    pub(super) fn new(plan: &Plan) -> OpenChange {
        OpenChange {
            source: source(plan.simulated),
            module: plan.unit.module.clone(),
            zone: zone(plan.zone),
            setting: plan.field.clone(),
            old_choice: plan.old_choice.clone(),
            new_choice: plan.new_choice.clone(),
            planned: utc(plan.created_at),
            snapshot: plan.snapshot.clone(),
            zone_id: plan.zone,
        }
    }
}

impl Recovered {
    /// A change that a person closed on their own word after `looked` was all that could be found out.
    pub(super) fn closed(
        plan: &Plan,
        looked: &Outcome,
        state: &'static str,
        notes: Vec<String>,
    ) -> Recovered {
        Recovered {
            source: source(plan.simulated),
            module: plan.unit.module.clone(),
            zone: zone(plan.zone),
            state,
            text: format!(
                "The change was closed without proof of what the unit holds.{}",
                looked.about_faults()
            ),
            codes: NewCodes::new(looked),
            notes,
        }
    }
}

/// How an open change was settled.
#[derive(Debug, Serialize)]
pub struct Recovered {
    pub source: Source,
    pub module: String,
    pub zone: String,
    pub state: &'static str,
    pub text: String,
    #[serde(flatten)]
    pub codes: NewCodes,
    pub notes: Vec<String>,
}
