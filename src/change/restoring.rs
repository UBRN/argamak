//! Putting a unit back as it is in a snapshot: every difference is shown, and each zone needs its own
//! approval.

use super::view::{Applied, Left, PlanView, Restored, SnapshotView, source};
use super::workshop::{Approve, Bench, Workshop, keep_plan, outcome_word, text};
use super::{Approval, Context, Disk, Failure, Outcome, Restore, Rules, apply_each, restore_plans};
use crate::common::now;
use crate::store::{Listed, Plan};

type Results = Vec<Result<Outcome, Failure>>;

impl Workshop {
    /// Every snapshot, the originals first.
    pub fn snapshots(&self) -> Result<Vec<SnapshotView>, String> {
        let list = self.disk.snapshots().map_err(text)?;
        Ok(list.into_iter().map(SnapshotView::new).collect())
    }

    /// Snapshots that are there and cannot be used, because no good copy is left.
    pub fn damaged_snapshots(&self) -> Result<Vec<String>, String> {
        self.disk.damaged_snapshots().map_err(text)
    }

    /// Compares a unit with a snapshot, shows every difference, and puts back what a person
    /// approves, zone by zone.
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
            let found = restore_plans(
                &mut bench.unit,
                bench.disk,
                &bench.rules,
                &context,
                Some(snapshot),
            );
            let found = found.map_err(text)?;
            let mut restored = differences(&from, &found, bench.disk)?;
            show(&restored);
            let results = bench.put_back(&context, &found.plans, &restored.plans, approve)?;
            restored.add(&found.plans, &results);
            Ok((restored, found.plans, results))
        })?;
        let (mut restored, plans, results) = worked;
        restored.notes = notes;
        for (plan, result) in plans.iter().zip(&results) {
            restored
                .notes
                .extend(self.log("restore", plan, outcome_word(result)));
        }
        Ok(restored)
    }
}

fn differences(from: &Listed, found: &Restore, disk: &mut Disk) -> Result<Restored, String> {
    let mut plans = Vec::new();
    for plan in &found.plans {
        plans.push(keep_plan(disk, plan, vec![])?);
    }
    let left = found.not_planned.iter().map(|(zone, reason)| Left {
        zone: format!("{zone:04X}"),
        reason: reason.to_string(),
    });
    Ok(Restored {
        source: source(from.simulated),
        snapshot: from.name.clone(),
        module: from.module.clone(),
        plans,
        not_planned: left.collect(),
        applied: Vec::new(),
        stopped: None,
        notes: Vec::new(),
    })
}

impl Bench<'_> {
    /// Applies the plans one after the other, until one is not approved or not proven.
    fn put_back(
        &mut self,
        first: &Context,
        plans: &[Plan],
        views: &[PlanView],
        approve: Approve,
    ) -> Result<Results, String> {
        // Each step takes a snapshot of its own. The names are found now, while nobody else uses
        // the store.
        let mut names = Vec::new();
        for number in 1..=plans.len() {
            let wanted = format!("{}-step{number}", first.snapshot_name);
            names.push(self.disk.free_name(&wanted).map_err(text)?);
        }
        let mut steps = views.iter().zip(names);
        let mut approval = |_: &Plan| {
            let (view, snapshot_name) = steps.next()?;
            let typed = approve(view)?;
            let context = Context {
                // It could be read a moment ago. If not now, this step and the rest are left, and the
                // result says so.
                now: now().ok()?,
                snapshot_name,
                ..first.clone()
            };
            Some(Approval { typed, context })
        };
        let rules: &Rules = &self.rules;
        Ok(apply_each(
            &mut self.unit,
            self.disk,
            rules,
            plans,
            &mut approval,
        ))
    }
}

impl Restored {
    fn add(&mut self, plans: &[Plan], results: &Results) {
        for ((plan, view), result) in plans.iter().zip(&self.plans).zip(results) {
            match result {
                Ok(outcome) => self.applied.push(Applied::new(&view.plan, plan, outcome)),
                Err(failure) => self.stopped = Some(failure.to_string()),
            }
        }
        if self.stopped.is_none() && self.applied.len() < plans.len() {
            let last = self
                .applied
                .last()
                .and_then(|done| done.new_fault_codes.as_ref());
            self.stopped = Some(match last.is_some_and(|codes| !codes.is_empty()) {
                true => "the last change brought a new fault code, so the rest was left".into(),
                false => "the rest was left as it is".into(),
            });
        }
    }
}
