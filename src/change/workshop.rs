//! One sitting at the workbench: the store is locked, a unit is opened for each step, and every
//! attempt is logged. This is what the command line and MCP call.
//!
//! Only the simulator can be worked on. A real adapter is refused before the store is touched or
//! anything is opened.

use super::module_unit::{ModuleUnit, Readings, codes_by_now};
use super::view::{self, Applied, PlanView};
use super::{
    Change, Context, Disk, Failure, FaultList, Outcome, Refusal, Rules, Vault, apply, plan,
    restore_plans, undo,
};
use crate::car::{Config, Memory};
use crate::common::{ZoneId, now, stamp};
use crate::knowledge::definitions::zone_file;
use crate::knowledge::{self, Module};
use crate::link::ChangeTransport;
use crate::store::{Attempt, ChangeState, Plan, Store};
use std::path::Path;

type Links = Box<dyn FnMut() -> Result<Box<dyn ChangeTransport>, String>>;

/// Shows a plan to a person and gives what was typed; `None` when nothing was.
pub type Approve<'a> = &'a mut dyn FnMut(&PlanView) -> Option<String>;

pub struct Workshop {
    config: Config,
    pub(super) disk: Disk,
    links: Links,
    /// What `recover` found out about the open change, if it looked.
    pub(super) looked: Option<Outcome>,
}

/// An open unit with everything a step needs.
pub(super) struct Bench<'a> {
    pub unit: ModuleUnit<'a>,
    pub rules: Rules,
    pub disk: &'a mut Disk,
}

/// What one step at a unit gave.
pub(super) struct Sitting<R> {
    pub result: R,
    /// What else a person has to know.
    pub notes: Vec<String>,
    /// What the unit has said about its fault codes by the time it was closed.
    pub codes: Option<FaultList>,
}

impl<R> Sitting<R> {
    /// The result of a step in which the fault codes are not what was asked for. They are a note then.
    pub fn with_codes_noted(mut self) -> (R, Vec<String>) {
        self.notes
            .extend(self.codes.as_ref().and_then(FaultList::note));
        (self.result, self.notes)
    }
}

/// How one change ended.
pub(super) type Tried = Result<Outcome, Failure>;

impl Sitting<Tried> {
    /// The result of a change, judged by everything that was heard until the unit was closed.
    pub fn with_codes_told(mut self) -> (Tried, Vec<String>) {
        let unsaid = tell_codes(&mut self.result, self.codes.as_ref());
        self.notes.extend(unsaid);
        (self.result, self.notes)
    }
}

/// Takes the fault codes at the end into a result. Gives a note when that has no place for them.
pub(super) fn tell_codes(result: &mut Tried, codes: Option<&FaultList>) -> Option<String> {
    let codes = codes?;
    match result {
        Ok(outcome) => outcome.hear_faults(codes),
        Err(Failure::Ended(outcome)) => outcome.hear_faults(codes),
        Err(Failure::Refused(_) | Failure::Unsettled(_)) => return codes.note_of_codes(),
    }
    None
}

const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

const NOTHING_TYPED: &str = "nothing was typed, so nothing was changed";

/// Outcomes for the log of an attempt that did not get to one.
pub(super) const STARTED: &str = "started";
const NOTHING_SENT: &str = "refused before anything was sent";

pub(super) fn text(error: impl ToString) -> String {
    error.to_string()
}

impl Workshop {
    /// Opens the store in `store` for the target of `config`.
    pub fn open(config: Config, store: &Path) -> Result<Workshop, String> {
        config.target.takes_changes()?;
        let target = config.target.clone();
        Workshop::with_links(config, store, Box::new(move || target.open_for_change()))
    }

    /// The same with links from elsewhere, so that a test can give a car that misbehaves.
    pub fn with_links(config: Config, store: &Path, links: Links) -> Result<Workshop, String> {
        let store = Store::open(&store.join("first"), &store.join("second")).map_err(text)?;
        Ok(Workshop {
            config,
            disk: Disk::new(store),
            links,
            looked: None,
        })
    }

    /// Opens the unit, runs one step and leaves the unit as it was found. An error means that the step did not
    /// even start, or gave nothing. `memory` is the one of the command, which may need more than one step.
    pub(super) fn at_unit<R>(
        &mut self,
        (profile, module): (&str, &str),
        memory: &Memory,
        step: impl FnOnce(&mut Bench) -> Result<R, String>,
    ) -> Result<Sitting<R>, String> {
        // A plan names its own profile, whatever the program was started with.
        let config = Config {
            profile: knowledge::load(profile)?,
            ..self.config.clone()
        };
        let module = config.profile.module(module)?;
        // Known without asking the unit, and a safety module must not be asked for this at all.
        if module.safety || module.variants.iter().all(|kind| kind.settings.is_empty()) {
            return Err(format!("nothing of module {} may be changed", module.name));
        }
        // A unit takes a change in this session only. Its plan says so, and only the simulator takes changes.
        let mut allowed = config.clone();
        allowed.allow_special_session(&module.name)?;
        let link = (self.links)()?;
        let mut readings = Readings::new();
        let worked = ModuleUnit::open(&allowed, link, module, memory)
            .and_then(|unit| self.sit(&config, module, unit, &mut readings, step));
        let codes = codes_by_now(&readings, memory, module);
        match worked {
            Ok((result, notes)) => Ok(Sitting {
                result,
                notes,
                codes,
            }),
            Err(reason) => {
                let codes = codes.and_then(|codes| codes.note_of_codes());
                Err(with_notes(reason, codes.into_iter().collect()))
            }
        }
    }

    /// The same with the open unit. `readings` gets its list of codes as it was read last.
    fn sit<R>(
        &mut self,
        config: &Config,
        module: &Module,
        mut unit: ModuleUnit,
        readings: &mut Readings,
        step: impl FnOnce(&mut Bench) -> Result<R, String>,
    ) -> Result<(R, Vec<String>), String> {
        let rules = match Rules::of(&config.profile, module, unit.variant) {
            Ok(rules) => rules,
            Err(reason) => return Err(unit.close().0.after(reason)),
        };
        let zones_dir = config.zones_dir.as_deref();
        let definitions =
            zones_dir.map(|dir| zone_file(Some(dir), module, &unit.variant.zone_file));
        let definitions = match definitions.transpose() {
            Ok(definitions) => definitions,
            Err(reason) => return Err(unit.close().0.after(reason)),
        };
        unit.zones = rules.known_zones(definitions.as_ref());
        let mut bench = Bench {
            unit,
            rules,
            disk: &mut self.disk,
        };
        let result = step(&mut bench);
        let (closed, codes) = bench.unit.close();
        *readings = codes;
        // What the step found out must not get lost because the unit went silent after it.
        let mut notes = closed.silent.map_or(closed.notes, |silent| vec![silent]);
        notes.extend(self.disk.take_notes());
        Ok((result?, notes))
    }

    // ---- plans

    /// Takes a snapshot and plans one change of one setting.
    pub fn plan(&mut self, module: &str, change: &Change) -> Result<PlanView, String> {
        let profile = self.config.profile.id.clone();
        let sitting = self.at_unit((&profile, module), &Memory::default(), |bench| {
            bench.rules.known_names(change)?;
            let context = bench.context()?;
            plan(&mut bench.unit, bench.disk, &bench.rules, &context, change).map_err(text)
        })?;
        let (planned, notes) = sitting.with_codes_noted();
        keep_plan(&mut self.disk, &planned, notes)
    }

    /// Plans to put one zone back as it is in a snapshot.
    pub fn plan_restore(
        &mut self,
        module: &str,
        zone: ZoneId,
        snapshot: &str,
    ) -> Result<PlanView, String> {
        let profile = self.config.profile.id.clone();
        let sitting = self.at_unit((&profile, module), &Memory::default(), |bench| {
            let context = bench.context()?;
            let from = Some(snapshot);
            restore_plans(&mut bench.unit, bench.disk, &bench.rules, &context, from).map_err(text)
        })?;
        let (restore, notes) = sitting.with_codes_noted();
        if let Some((_, reason)) = restore.not_planned.iter().find(|(id, _)| *id == zone) {
            return Err(reason.to_string());
        }
        let same =
            || format!("zone {zone:04X} is as it is in {snapshot}; there is nothing to put back");
        let plan = restore.plans.iter().find(|plan| plan.zone == zone);
        keep_plan(&mut self.disk, plan.ok_or_else(same)?, notes)
    }

    /// A plan that was made before.
    pub fn show(&self, name: &str) -> Result<PlanView, String> {
        let plan = self.disk.load_plan(name).map_err(text)?;
        Ok(PlanView::new(name, &plan, Vec::new()))
    }

    // ---- changes

    /// Applies one plan after a person typed its phrase. `Ok` means verified and recorded.
    pub fn apply(&mut self, name: &str, approve: Approve) -> Result<Applied, String> {
        self.apply_in(name, approve, &Memory::default())
    }

    fn apply_in(
        &mut self,
        name: &str,
        approve: Approve,
        memory: &Memory,
    ) -> Result<Applied, String> {
        let plan = self.disk.load_plan(name).map_err(text)?;
        self.refuse_open()?;
        let view = PlanView::new(name, &plan, Vec::new());
        let typed = approve(&view).ok_or(NOTHING_TYPED)?;
        let unit = (plan.unit.profile.as_str(), plan.unit.module.as_str());
        // Written first, so that a run that is killed leaves a line too.
        let early = self.log("apply", &plan, STARTED);
        let worked = self.at_unit(unit, memory, |bench| {
            let context = bench.context()?;
            let (unit, rules) = (&mut bench.unit, &bench.rules);
            Ok(apply(unit, bench.disk, rules, &context, &plan, &typed))
        });
        let worked = worked.map_err(|reason| {
            let late = self.log("apply", &plan, NOTHING_SENT);
            with_notes(reason, [early.clone(), late].concat())
        })?;
        let (applied, notes) = worked.with_codes_told();
        let late = self.log("apply", &plan, outcome_word(&applied));
        let notes = [notes, early, late].concat();
        finished(name, &plan, applied, notes)
    }

    /// Takes back the newest verified change, with the approval of a person.
    pub fn undo(&mut self, approve: Approve) -> Result<Applied, String> {
        let last = self.disk.newest_verified(true).map_err(text)?;
        let last = last.ok_or_else(|| Refusal::NothingToUndo.to_string())?;
        let unit = (last.unit.profile.as_str(), last.unit.module.as_str());
        let memory = Memory::default();
        let sitting = self.at_unit(unit, &memory, |bench| {
            let context = bench.context()?;
            undo(&mut bench.unit, bench.disk, &bench.rules, &context).map_err(text)
        })?;
        let (planned, notes) = sitting.with_codes_noted();
        let view = keep_plan(&mut self.disk, &planned, notes)?;
        match self.apply_in(&view.plan, approve, &memory) {
            Ok(done) => Ok(Applied {
                notes: [view.notes, done.notes].concat(),
                ..done
            }),
            Err(reason) => Err(with_notes(reason, view.notes)),
        }
    }

    fn refuse_open(&self) -> Result<(), String> {
        match self.disk.open_change().map_err(text)? {
            Some(open) => Err(Refusal::OpenChange(open.zone).to_string()),
            None => Ok(()),
        }
    }

    /// Adds the attempt to the log. A log that cannot be written does not undo what happened, so it
    /// is a note.
    #[must_use]
    pub(super) fn log(
        &mut self,
        action: &'static str,
        plan: &Plan,
        outcome: &'static str,
    ) -> Vec<String> {
        let attempt = Attempt {
            // A clock that cannot be read is no reason to leave the attempt out; 0 shows it.
            at: now().unwrap_or_default(),
            action,
            simulated: plan.simulated,
            module: &plan.unit.module,
            zone: plan.zone,
            field: &plan.field,
            old_choice: &plan.old_choice,
            new_choice: &plan.new_choice,
            outcome,
        };
        let failed = self.disk.log(&attempt).err();
        let note = failed.map(|e| format!("this attempt is missing from the log: {e}"));
        note.into_iter().collect()
    }
}

impl Bench<'_> {
    pub fn context(&self) -> Result<Context, String> {
        let now = now()?;
        let wanted = format!("{}-{}", self.rules.kind.module, stamp(now));
        Ok(Context {
            now,
            snapshot_name: self.disk.free_name(&wanted).map_err(text)?,
            tool_version: TOOL_VERSION.to_owned(),
            simulated: true,
        })
    }
}

/// Keeps a plan, so that it can be shown and applied by the name in the result.
pub(super) fn keep_plan(
    disk: &mut Disk,
    plan: &Plan,
    notes: Vec<String>,
) -> Result<PlanView, String> {
    let wanted = format!("{}-{:04X}", plan.snapshot, plan.zone);
    let name = disk.save_plan(&wanted, plan).map_err(text)?;
    Ok(PlanView::new(&name, plan, notes))
}

/// How an attempt ended, for the log.
pub(super) fn outcome_word(result: &Result<Outcome, Failure>) -> &'static str {
    match result {
        Ok(outcome) => view::state_word(outcome.state()),
        Err(Failure::Refused(_)) => NOTHING_SENT,
        Err(Failure::Unsettled(_)) => "not settled",
        Err(Failure::Ended(outcome)) => match outcome.state() {
            ChangeState::Verified if outcome.in_one_copy => "verified, recorded in one copy",
            ChangeState::Verified => "verified but not recorded",
            other => view::state_word(other),
        },
    }
}

/// A result for a person, or an error that says what is known.
pub(super) fn finished(
    name: &str,
    plan: &Plan,
    result: Result<Outcome, Failure>,
    notes: Vec<String>,
) -> Result<Applied, String> {
    match result {
        Ok(outcome) => Ok(Applied {
            notes,
            ..Applied::new(name, plan, &outcome)
        }),
        Err(failure) => Err(with_notes(failure.to_string(), notes)),
    }
}

pub(super) fn with_notes(reason: String, notes: Vec<String>) -> String {
    [vec![reason], notes].concat().join(" Note: ")
}
