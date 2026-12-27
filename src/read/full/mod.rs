//! Everything a car lets anybody read, in one go: the standard services, and the modules a person names.
//! What cannot be read keeps its reason, and the rest goes on. The result says whose car it is, so it is
//! made for a private file and for nothing else.

mod file;
mod meaning;
mod talk;

pub use file::{FullRead, FullSummary};

use super::identify::read_identifiers;
use super::report::Open;
use super::{Faults, Status, faults, module_faults, plan_faults, plan_zones, read_zones, status};
use crate::car::Config;
use crate::common::{ZoneId, now, utc};
use crate::knowledge::CanId;
use crate::knowledge::definitions::is_identification;
use crate::link::Reused;
use file::{FORMAT, ModuleRead, Part};
use meaning::{Meaning, Ranges, Reply};
use talk::{Answer, Listed, Service, Talk};

/// Reads everything. `keep` is given what there is after every step, so that a broken off reading is
/// not lost; an error from it ends the reading.
pub fn full_read(
    config: &Config,
    modules: &[String],
    open: Open,
    keep: &mut dyn FnMut(&FullRead) -> Result<(), String>,
) -> Result<FullRead, String> {
    for name in modules {
        config.profile.module(name)?;
    }
    let mut full = FullRead {
        argamak_full_read: FORMAT,
        version: env!("CARGO_PKG_VERSION"),
        source: config.target.source(),
        time: utc(now()?),
        connection: config.target.kind(),
        profile: config.profile.id.clone(),
        finished: false,
        adapter: Part::default(),
        faults: Part::default(),
        warning_light: Part::default(),
        live: Part::default(),
        freeze_frame: Part::default(),
        vehicle: Part::default(),
        test_results: Part::default(),
        modules: Vec::new(),
    };
    keep(&full)?;
    // One connection is used to the end, unless a step leaves it uncertain.
    let link = Reused::default();
    let mut state = status(config, link.next(&mut *open)?);
    let no_unit = |state: &Result<Status, String>| {
        state
            .as_ref()
            .map_or(true, |state| state.control_units.is_empty())
    };
    // Everything hangs on this answer, so one that got lost is asked for once more.
    if no_unit(&state)
        && let Ok(link) = link.next(&mut *open)
    {
        state = status(config, link);
    }
    if let Ok(state) = &state {
        full.source = state.source;
    }
    let answers = !no_unit(&state);
    let silent = match &state {
        Ok(state) => state.car_reason.clone(),
        Err(reason) => Some(reason.clone()),
    };
    full.adapter = Part::new(state, |state| {
        let missing = [&state.voltage_reason, &state.car_reason];
        joined(missing.into_iter().flatten().cloned())
    });
    keep(&full)?;
    let mut next = || link.next(&mut *open);
    if answers {
        let mut read = || next().and_then(|link| faults(config, link));
        let first = read();
        // Many cars give no permanent codes, which is no reason to ask again.
        let found = match first
            .as_ref()
            .is_ok_and(|one| one.stored.ok && one.pending.ok)
        {
            true => first,
            false => better(first, read()),
        };
        full.faults = Part::new(found, |found| {
            let lists = [
                ("stored", &found.stored),
                ("pending", &found.pending),
                ("permanent", &found.permanent),
            ];
            let missing = lists.into_iter().filter(|(_, list)| !list.ok);
            joined(missing.map(|(name, list)| {
                format!("{name}: {}", list.reason.as_deref().unwrap_or("not whole"))
            }))
        });
        keep(&full)?;
        standard(config, &mut next, &mut full, keep)?;
    } else {
        let reason = silent.unwrap_or_else(|| "the car did not answer".into());
        let reason = || format!("not tried, because the first question failed: {reason}");
        full.faults = Part::not_read(reason());
        for part in [
            &mut full.warning_light,
            &mut full.live,
            &mut full.freeze_frame,
            &mut full.vehicle,
            &mut full.test_results,
        ] {
            *part = Part::not_read(reason());
        }
    }
    for name in modules {
        full.modules.push(module(config, &mut next, name)?);
        keep(&full)?;
    }
    full.finished = true;
    keep(&full)?;
    Ok(full)
}

fn joined(reasons: impl Iterator<Item = String>) -> Option<String> {
    let reasons: Vec<String> = reasons.collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// The reading with more whole lists, the first one when both have as many.
fn better(first: Result<Faults, String>, second: Result<Faults, String>) -> Result<Faults, String> {
    let whole = |found: &Result<Faults, String>| {
        let lists = |one: &Faults| [one.stored.ok, one.pending.ok, one.permanent.ok];
        let lists = found.as_ref().map(lists).ok();
        lists.map(|lists| lists.into_iter().filter(|ok| *ok).count())
    };
    match whole(&second) > whole(&first) {
        true => second,
        false => first,
    }
}

/// The replies as a part. What was not listed whole or not answered makes it incomplete.
fn part(listed: &Listed, replies: Vec<Reply>) -> Part<Vec<Reply>> {
    let units = listed.problems.iter();
    let units = units.map(|(unit, why)| format!("control unit {unit}: {why}"));
    let failed = replies.iter().filter(|one| one.reason.is_some()).count();
    let failed =
        (failed > 0).then(|| format!("{failed} of {} have a reason of their own", replies.len()));
    let missing = joined(units.chain(failed));
    match (replies.is_empty(), missing) {
        (true, None) => Part::not_offered("no control unit has any".into()),
        (true, Some(missing)) => Part::not_read(missing),
        (false, missing) => Part::new(Ok(replies), |_| missing),
    }
}

/// The five parts every car has in the same form.
fn standard(
    config: &Config,
    open: Open,
    full: &mut FullRead,
    keep: &mut dyn FnMut(&FullRead) -> Result<(), String>,
) -> Result<(), String> {
    const LIGHT: u8 = 0x01;
    const FRAME_CODE: u8 = 0x02;
    let mut talk = Talk::new(config, open);
    let mut ranges = Ranges::default();
    match talk.list(Service::Live) {
        Err(reason) => {
            full.warning_light = Part::not_read(reason.clone());
            full.live = Part::not_read(reason);
        }
        Ok(listed) => {
            let light = talk.collect(Service::Live, &listed, |_, id| id == LIGHT);
            let light = light.iter().map(|one| meaning::reply(one, meaning::light));
            full.warning_light = part(&listed, light.collect());
            keep(full)?;
            let values = talk.collect(Service::Live, &listed, |_, id| id != LIGHT);
            ranges = Ranges::new(listed.clone(), &values);
            full.live = part(&listed, valued(&ranges, &values));
        }
    }
    keep(full)?;
    full.freeze_frame = match talk.list(Service::FreezeFrame) {
        Err(reason) => Part::not_read(format!(
            "{reason}. Many cars keep no freeze frame while no fault is stored"
        )),
        Ok(listed) => {
            let codes = talk.collect(Service::FreezeFrame, &listed, |_, id| id == FRAME_CODE);
            // Without a code there is no frame, and what comes then are zeros and not values.
            let units = |kept: bool| -> Vec<CanId> {
                let is = |one: &&Answer| {
                    one.data
                        .as_ref()
                        .is_ok_and(|data| (data != &[0, 0]) == kept)
                };
                codes.iter().filter(is).map(|one| one.unit).collect()
            };
            let (kept, empty) = (units(true), units(false));
            let values = talk.collect(Service::FreezeFrame, &listed, |unit, id| {
                id != FRAME_CODE && !empty.contains(&unit)
            });
            let values = values.iter().map(|one| {
                meaning::reply(one, |data| match kept.contains(&one.unit) {
                    true => ranges.value(one.unit, one.id, data),
                    false => Err(
                        "it is not known whether a frame was kept, so this may be no value".into(),
                    ),
                })
            });
            let codes = codes
                .iter()
                .map(|one| meaning::reply(one, meaning::frame_code));
            part(&listed, codes.chain(values).collect())
        }
    };
    keep(full)?;
    full.vehicle = all(&mut talk, Service::VehicleInfo, meaning::about);
    keep(full)?;
    full.test_results = all(&mut talk, Service::TestResults, meaning::tests);
    keep(full)
}

/// Everything one service lists.
fn all(
    talk: &mut Talk,
    service: Service,
    meant: fn(u8, &[u8]) -> Result<Option<Meaning>, String>,
) -> Part<Vec<Reply>> {
    let listed = match talk.list(service) {
        Err(reason) => return Part::not_read(reason),
        Ok(listed) => listed,
    };
    let answers = talk.collect(service, &listed, |_, _| true);
    let one = |one: &Answer| meaning::reply(one, |data| meant(one.id, data));
    part(&listed, answers.iter().map(one).collect())
}

fn valued(ranges: &Ranges, answers: &[Answer]) -> Vec<Reply> {
    let one = |one: &Answer| meaning::reply(one, |data| ranges.value(one.unit, one.id, data));
    answers.iter().map(one).collect()
}

/// One module. Nothing is asked that its profile does not name.
fn module(config: &Config, open: Open, name: &str) -> Result<ModuleRead, String> {
    let module = config.profile.module(name)?;
    let mut dids: Vec<ZoneId> = module.identify.clone();
    // The serial number and the like. A safety module is asked for its codes and its kind only.
    let more = module.identity.iter().filter(|_| !module.safety);
    let mut more: Vec<ZoneId> = more.filter(|did| !dids.contains(did)).copied().collect();
    // Every unit has the standard ones. Another may be refused, and that can open another session.
    more.sort_by_key(|did| !is_identification(*did));
    dids.extend(more);
    let identification = match dids.is_empty() {
        true => Part::not_offered("the profile names no identification for this module".into()),
        false => {
            let found = open().and_then(|link| read_identifiers(config, link, module, &dids, true));
            Part::new(found, |found| {
                let failed = found.identifiers.iter().filter(|one| !one.ok);
                let failed = failed.map(|one| {
                    format!(
                        "{}: {}",
                        one.id,
                        one.reason.as_deref().unwrap_or("not read")
                    )
                });
                joined(failed.chain(found.cleanup.clone()))
            })
        }
    };
    let faults = match plan_faults(config, name) {
        Err(reason) => Part::not_offered(reason),
        Ok(_) => {
            let found = open().and_then(|link| module_faults(config, link, name));
            Part::new(found, |found| {
                joined(found.reason.iter().chain(&found.cleanup).cloned())
            })
        }
    };
    let has_definitions = module.zone_file.is_some() || !module.variants.is_empty();
    let settings = match plan_zones(config, name, None) {
        Err(reason) if config.zones_dir.is_none() || !has_definitions => Part::not_offered(reason),
        Err(reason) => Part::not_read(reason),
        Ok(plan) => {
            let found = open().and_then(|link| read_zones(config, link, plan, true));
            Part::new(found, |found| {
                let failed = found.zones.iter().filter(|zone| !zone.ok).count();
                (!found.complete).then(|| match failed {
                    0 => "how the module was left is not certain, see its notes".to_owned(),
                    _ => format!(
                        "{failed} of {} zones have a reason of their own",
                        found.zones.len()
                    ),
                })
            })
        }
    };
    Ok(ModuleRead {
        module: module.name.clone(),
        identification,
        faults,
        settings,
    })
}
