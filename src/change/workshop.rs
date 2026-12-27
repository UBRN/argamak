//! One sitting at the workbench: the store is locked, a unit is opened for each step, and every
//! attempt is logged. This is what the command line and MCP call.
//!
//! Only the simulator can be worked on. A real adapter is refused before the store is touched or
//! anything is opened.

use super::module_unit::ModuleUnit;
use super::view::{self, Applied, Left, PlanView, Restored, SnapshotView};
use super::{
    Approval, Change, Context, Disk, Failure, Outcome, Refusal, Rules, Vault, apply, apply_each,
    plan, restore_plans, undo,
};
use crate::car::Config;
use crate::common::{Source, ZoneId, now, stamp};
use crate::knowledge;
use crate::knowledge::definitions::zone_file;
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
}

/// An open unit with everything a step needs.
pub(super) struct Bench<'a> {
    pub unit: ModuleUnit<'a>,
    pub rules: Rules,
    pub disk: &'a mut Disk,
}

const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

const NOTHING_TYPED: &str = "nothing was typed, so nothing was changed";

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
        })
    }

    /// Opens the unit, runs one step and leaves the unit as it was found. Gives the result of the
    /// step with what else a person has to know.
    pub(super) fn at_unit<R>(
        &mut self,
        (profile, module): (&str, &str),
        step: impl FnOnce(&mut Bench) -> R,
    ) -> Result<(R, Vec<String>), String> {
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
        let link = (self.links)()?;
        if link.source() != Source::Simulator {
            return Err("settings can be changed in the simulator only".into());
        }
        let mut unit = ModuleUnit::open(&config, link, module)?;
        let rules = Rules::of(&config.profile, module, unit.variant);
        let zones_dir = config.zones_dir.as_deref();
        let definitions =
            zones_dir.map(|dir| zone_file(Some(dir), module, &unit.variant.zone_file));
        let definitions = match definitions.transpose() {
            Ok(definitions) => definitions,
            Err(reason) => return Err(give_up(unit, reason)),
        };
        unit.zones = rules.known_zones(definitions.as_ref());
        let mut bench = Bench {
            unit,
            rules,
            disk: &mut self.disk,
        };
        let result = step(&mut bench);
        // What the step found out must not get lost because the unit went silent after it.
        let mut notes = match bench.unit.close() {
            Ok(closed) => closed.notes,
            Err(silent) => vec![silent],
        };
        notes.extend(self.disk.take_notes());
        Ok((result, notes))
    }

    // ---- plans

    /// Takes a snapshot and plans one change of one setting.
    pub fn plan(&mut self, module: &str, change: &Change) -> Result<PlanView, String> {
        let profile = self.config.profile.id.clone();
        let (planned, notes) = self.at_unit((&profile, module), |bench| {
            bench.rules.known_names(change)?;
            let context = bench.context()?;
            plan(&mut bench.unit, bench.disk, &bench.rules, &context, change).map_err(text)
        })?;
        self.keep_plan(&planned?, notes)
    }

    /// Plans to put one zone back as it is in a snapshot.
    pub fn plan_restore(
        &mut self,
        module: &str,
        zone: ZoneId,
        snapshot: &str,
    ) -> Result<PlanView, String> {
        let profile = self.config.profile.id.clone();
        let (restore, notes) = self.at_unit((&profile, module), |bench| {
            let context = bench.context()?;
            let from = Some(snapshot);
            restore_plans(&mut bench.unit, bench.disk, &bench.rules, &context, from).map_err(text)
        })?;
        let restore = restore?;
        if let Some((_, reason)) = restore.not_planned.iter().find(|(id, _)| *id == zone) {
            return Err(reason.to_string());
        }
        let same =
            || format!("zone {zone:04X} is as it is in {snapshot}; there is nothing to put back");
        let plan = restore.plans.iter().find(|plan| plan.zone == zone);
        self.keep_plan(plan.ok_or_else(same)?, notes)
    }

    fn keep_plan(&mut self, plan: &Plan, notes: Vec<String>) -> Result<PlanView, String> {
        let name = format!("{}-{:04X}", plan.snapshot, plan.zone);
        self.disk.save_plan(&name, plan).map_err(text)?;
        Ok(PlanView::new(&name, plan, notes))
    }

    /// A plan that was made before.
    pub fn show(&self, name: &str) -> Result<PlanView, String> {
        let plan = self.disk.load_plan(name).map_err(text)?;
        Ok(PlanView::new(name, &plan, Vec::new()))
    }

    // ---- changes

    /// Applies one plan after a person typed its phrase. `Ok` means verified and recorded.
    pub fn apply(&mut self, name: &str, approve: Approve) -> Result<Applied, String> {
        let plan = self.disk.load_plan(name).map_err(text)?;
        self.refuse_open()?;
        let view = PlanView::new(name, &plan, Vec::new());
        let typed = approve(&view).ok_or(NOTHING_TYPED)?;
        let unit = (plan.unit.profile.as_str(), plan.unit.module.as_str());
        let (applied, notes) = self.at_unit(unit, |bench| {
            let context = bench.context()?;
            let unit = &mut bench.unit;
            Ok::<_, String>(apply(
                unit,
                bench.disk,
                &bench.rules,
                &context,
                &plan,
                &typed,
            ))
        })?;
        let applied = applied?;
        let notes = [notes, self.log("apply", &plan, &applied)].concat();
        finished(name, &plan, applied, notes)
    }

    /// Takes back the newest verified change, with the approval of a person.
    pub fn undo(&mut self, approve: Approve) -> Result<Applied, String> {
        let last = self.disk.newest_verified(true).map_err(text)?;
        let last = last.ok_or_else(|| Refusal::NothingToUndo.to_string())?;
        let unit = (last.unit.profile.as_str(), last.unit.module.as_str());
        let (planned, notes) = self.at_unit(unit, |bench| {
            let context = bench.context()?;
            undo(&mut bench.unit, bench.disk, &bench.rules, &context).map_err(text)
        })?;
        let view = self.keep_plan(&planned?, notes)?;
        self.apply(&view.plan, approve)
    }

    /// Every snapshot, the originals first.
    pub fn snapshots(&self) -> Result<Vec<SnapshotView>, String> {
        let list = self.disk.snapshots().map_err(text)?;
        Ok(list.into_iter().map(SnapshotView::new).collect())
    }

    /// Compares a unit with a snapshot, shows every difference, and puts back what a person approves,
    /// zone by zone.
    pub fn restore(
        &mut self,
        snapshot: &str,
        show: &mut dyn FnMut(&Restored),
        approve: Approve,
    ) -> Result<Restored, String> {
        let list = self.disk.snapshots().map_err(text)?;
        let from = list.into_iter().find(|listed| listed.name == snapshot);
        let from = from.ok_or_else(|| {
            format!("there is no good snapshot named {snapshot}; restore without a name lists them")
        })?;
        let (worked, notes) = self.at_unit((&from.profile, &from.module), |bench| {
            let context = bench.context()?;
            let (unit, rules) = (&mut bench.unit, &bench.rules);
            let found = restore_plans(unit, bench.disk, rules, &context, Some(snapshot));
            let found = found.map_err(text)?;
            let named = |plan: &Plan| format!("{}-{:04X}", plan.snapshot, plan.zone);
            let left = found.not_planned.iter().map(|(zone, reason)| Left {
                zone: format!("{zone:04X}"),
                reason: reason.to_string(),
            });
            let views = found
                .plans
                .iter()
                .map(|plan| PlanView::new(&named(plan), plan, vec![]));
            let mut restored = Restored {
                source: view::source(from.simulated),
                snapshot: snapshot.to_owned(),
                module: from.module.clone(),
                plans: views.collect(),
                not_planned: left.collect(),
                applied: Vec::new(),
                stopped: None,
                notes: Vec::new(),
            };
            show(&restored);
            let mut contexts = Vec::new();
            for number in 1..=found.plans.len() {
                contexts.push(bench.numbered(&context.snapshot_name, number)?);
            }
            let mut steps = restored.plans.iter().zip(contexts);
            let results = apply_each(
                &mut bench.unit,
                bench.disk,
                &bench.rules,
                &found.plans,
                &mut |_| {
                    let (view, context) = steps.next()?;
                    let typed = approve(view)?;
                    let now = now().ok()?;
                    Some(Approval {
                        typed,
                        context: Context { now, ..context },
                    })
                },
            );
            for (plan, result) in found.plans.iter().zip(&results) {
                match result {
                    Ok(outcome) => {
                        let applied = Applied::new(&named(plan), plan, outcome);
                        restored.applied.push(applied);
                    }
                    Err(failure) => restored.stopped = Some(failure.to_string()),
                }
            }
            if restored.stopped.is_none() && restored.applied.len() < found.plans.len() {
                restored.stopped = Some(match results.last() {
                    Some(Ok(outcome)) if has_new_codes(outcome) => {
                        "the last change brought a new fault code, so the rest was left".into()
                    }
                    _ => "the rest was left as it is".into(),
                });
            }
            Ok::<_, String>((restored, found.plans, results))
        })?;
        let (mut restored, plans, results) = worked?;
        restored.notes = notes;
        for (plan, result) in plans.iter().zip(&results) {
            restored.notes.extend(self.log("restore", plan, result));
        }
        Ok(restored)
    }

    fn refuse_open(&self) -> Result<(), String> {
        match self.disk.open_change().map_err(text)? {
            Some(open) => Err(Refusal::OpenChange(open.zone).to_string()),
            None => Ok(()),
        }
    }

    /// Adds the attempt to the log. A log that cannot be written does not undo what happened, so it
    /// is a note.
    pub(super) fn log(
        &mut self,
        action: &'static str,
        plan: &Plan,
        result: &Result<Outcome, Failure>,
    ) -> Vec<String> {
        let outcome = match result {
            Ok(outcome) => view::state_word(outcome.state()),
            Err(Failure::Refused(_)) => "refused before anything was sent",
            Err(Failure::Unsettled(_)) => "not settled",
            Err(Failure::Ended(outcome)) => match outcome.state() {
                ChangeState::Verified => "verified but not recorded",
                other => view::state_word(other),
            },
        };
        let attempt = Attempt {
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

    /// The context of one of several steps that follow a snapshot.
    fn numbered(&self, snapshot: &str, number: usize) -> Result<Context, String> {
        let snapshot_name = self.disk.free_name(&format!("{snapshot}-step{number}"));
        Ok(Context {
            snapshot_name: snapshot_name.map_err(text)?,
            ..self.context()?
        })
    }
}

fn has_new_codes(outcome: &Outcome) -> bool {
    outcome
        .new_faults
        .as_ref()
        .is_some_and(|codes| !codes.is_empty())
}

/// Leaves the unit as it was found and gives the reason, with what went wrong on the way out.
fn give_up(unit: ModuleUnit, reason: String) -> String {
    match unit.close().map(|closed| closed.cleanup) {
        Ok(None) => reason,
        Ok(Some(cleanup)) => format!("{reason}; {cleanup}"),
        Err(silent) => format!("{reason}; {silent}"),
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
        Err(failure) => {
            let mut lines = vec![failure.to_string()];
            lines.extend(notes);
            Err(lines.join(" Note: "))
        }
    }
}
