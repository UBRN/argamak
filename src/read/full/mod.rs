//! Everything a car lets anybody read, in one go: the standard services, and the modules a person names.
//! What cannot be read keeps its reason, and the rest goes on. The result says whose car it is, so it is
//! made for a private file and for nothing else.

mod file;
mod meaning;
mod standard;
mod talk;

pub use file::{FullRead, FullSummary};

use super::faults::Lists;
use super::identify::read_identifiers;
use super::module_faults::{ModuleReadings, each_once};
use super::report::Open;
use super::status::status_in;
use super::zones::read_zones_in;
use super::{Faults, Identified, ModuleFaults, Status, Zones, plan_faults, plan_zones};
use crate::car::{Config, Heard, Memory};
use crate::common::{ZoneId, now, utc};
use crate::knowledge::Module;
use crate::knowledge::definitions::is_identification;
use crate::link::{Reused, Transport};
use file::{FORMAT, ModuleRead, Part};
use standard::Standard;
use talk::Talk;

type Keep<'a> = &'a mut dyn FnMut(&FullRead) -> Result<(), String>;

/// Reads everything. `keep` is given what there is after every step, so that a broken off reading is
/// not lost; an error from it ends the reading.
pub fn full_read(
    config: &Config,
    modules: &[String],
    open: Open,
    keep: Keep,
) -> Result<FullRead, String> {
    let modules = each_once(config, modules)?;
    let memory = Memory::default();
    let mut reading = Reading::new(config, &memory, keep)?;
    reading.save()?;
    // One connection is used to the end, unless a step leaves it uncertain.
    let link = Reused::default();
    let mut next = || link.next(&mut *open);
    let state = first_state(config, next()?, &mut next, &memory);
    let answers = !no_unit(&state);
    let silent = match &state {
        Ok(state) => state.car_reason.clone(),
        Err(reason) => Some(reason.clone()),
    };
    if !answers {
        let reason = silent.unwrap_or_else(|| "the car did not answer".into());
        reading.leave_out(&format!(
            "not tried, because the first question failed: {reason}"
        ));
    }
    if let Ok(state) = &state {
        reading.full.source = state.source;
    }
    reading.full.adapter = Part::new(state, |state| {
        let missing = [&state.voltage_reason, &state.car_reason];
        joined(missing.into_iter().flatten().cloned())
    });
    reading.save()?;
    if answers {
        reading.lists.read(&mut next);
        reading.save()?;
        let mut talk = Talk::new(config, &mut next, &memory, reading.lists.tries.clone());
        for step in Standard::STEPS {
            step(&mut reading.standard, &mut talk);
            reading.save()?;
        }
    }
    for one in modules {
        let (read, codes) = module(config, &mut next, one, &memory);
        reading.full.modules.push(read);
        reading.modules.push((one, codes));
        reading.save()?;
    }
    reading.full.finished = true;
    reading.save()?;
    Ok(reading.full)
}

fn no_unit(state: &Result<Status, String>) -> bool {
    let units = state.as_ref().map(|state| &state.control_units);
    units.map_or(true, Vec::is_empty)
}

/// The adapter and who answers the first question. Everything hangs on that answer, so one that got lost is
/// asked for once more. It is one question all the same, with one limit.
fn first_state(
    config: &Config,
    link: Box<dyn Transport>,
    open: Open,
    memory: &Memory,
) -> Result<Status, String> {
    let mut question = None;
    let mut first = status_in(config, link, memory, &mut question);
    if no_unit(&first) && question.is_none_or(|begun| begun.is_open()) {
        match open() {
            Ok(link) => {
                let second = status_in(config, link, memory, &mut question);
                if first.is_err() || !no_unit(&second) {
                    return second;
                }
            }
            Err(why) => {
                let first = match &mut first {
                    Ok(state) => state.car_reason.get_or_insert_default(),
                    Err(reason) => reason,
                };
                first.push_str(&format!("; there was no second connection: {why}"));
            }
        }
    }
    first
}

/// A reading that goes on. What was heard last can change what an earlier part is worth, so everything is
/// judged again before it is kept.
struct Reading<'a> {
    memory: Memory,
    full: FullRead,
    lists: Lists<'a>,
    standard: Standard,
    /// Beside each module in `full`: its list of codes as it was read, when it has one.
    modules: Vec<(&'a Module, Option<ModuleReadings<'a>>)>,
    keep: Keep<'a>,
}

impl<'a> Reading<'a> {
    fn new(config: &'a Config, memory: &Memory, keep: Keep<'a>) -> Result<Reading<'a>, String> {
        Ok(Reading {
            memory: memory.clone(),
            full: FullRead {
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
            },
            lists: Lists::new(config, memory),
            standard: Standard::default(),
            modules: Vec::new(),
            keep,
        })
    }

    /// Notes for all standard parts why they are not read.
    fn leave_out(&mut self, why: &str) {
        self.lists.leave_out(why.to_owned());
        for part in [
            &mut self.full.warning_light,
            &mut self.full.live,
            &mut self.full.freeze_frame,
            &mut self.full.vehicle,
            &mut self.full.test_results,
        ] {
            *part = Part::not_read(why.to_owned());
        }
    }

    fn save(&mut self) -> Result<(), String> {
        let heard = self.memory.heard();
        self.lists.counts = self.standard.counts(&heard);
        self.full.judge_lists(&self.lists, &heard);
        self.standard.judge(&mut self.full, &heard);
        for (read, (module, codes)) in self.full.modules.iter_mut().zip(&self.modules) {
            read.judge(module, codes.as_ref(), &heard);
        }
        (self.keep)(&self.full)
    }
}

fn joined(reasons: impl Iterator<Item = String>) -> Option<String> {
    let reasons: Vec<String> = reasons.collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

impl FullRead {
    fn judge_lists(&mut self, lists: &Lists, heard: &Heard) {
        self.faults = Part::new(lists.judged(heard), |found: &Faults| {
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
        // The adapter was given more settings for the lists, and what it said to them is about it.
        if let (Some(state), Some(found)) = (&mut self.adapter.data, &self.faults.data) {
            let new = found
                .notes
                .iter()
                .filter(|note| !state.notes.contains(note));
            let new: Vec<String> = new.cloned().collect();
            state.notes.extend(new);
        }
    }
}

impl ModuleRead {
    fn judge(&mut self, module: &Module, codes: Option<&ModuleReadings>, heard: &Heard) {
        let strays = &heard.strays;
        self.identification.again(
            |found| found.take_back(strays, module),
            missing_identification,
        );
        if let Some(codes) = codes {
            self.faults = Part::new(codes.judged(heard), |found: &ModuleFaults| {
                joined(found.reason.iter().chain(&found.cleanup).cloned())
            });
        }
        self.settings
            .again(|found| found.take_back(strays, module), missing_settings);
    }
}

fn missing_identification(found: &Identified) -> Option<String> {
    let failed = found.identifiers.iter().filter(|one| !one.ok);
    let failed = failed.map(|one| {
        let why = one.reason.as_deref().unwrap_or("not read");
        format!("{}: {why}", one.id)
    });
    joined(failed.chain(found.cleanup.clone()))
}

fn missing_settings(found: &Zones) -> Option<String> {
    let failed = found.zones.iter().filter(|zone| !zone.ok).count();
    (!found.complete).then(|| match failed {
        0 => "how the module was left is not certain, see its notes".to_owned(),
        _ => format!(
            "{failed} of {} zones have a reason of their own",
            found.zones.len()
        ),
    })
}

/// One module, with its list of codes as it was read. Nothing is asked that its profile does not name.
fn module<'a>(
    config: &'a Config,
    open: Open,
    module: &'a Module,
    memory: &Memory,
) -> (ModuleRead, Option<ModuleReadings<'a>>) {
    let name = &module.name;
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
            let link = open();
            let found =
                link.and_then(|link| read_identifiers(config, link, module, &dids, true, memory));
            Part::new(found, missing_identification)
        }
    };
    let (faults, codes) = match plan_faults(config, name) {
        Err(reason) => (Part::not_offered(reason), None),
        Ok(_) => {
            let codes = ModuleReadings::read(config, open(), module, memory);
            (Part::default(), Some(codes))
        }
    };
    let has_definitions = module.zone_file.is_some() || !module.variants.is_empty();
    let settings = match plan_zones(config, name, None) {
        Err(reason) if config.zones_dir.is_none() || !has_definitions => Part::not_offered(reason),
        Err(reason) => Part::not_read(reason),
        Ok(plan) => {
            let found = open().and_then(|link| read_zones_in(config, link, plan, true, memory));
            Part::new(found, missing_settings)
        }
    };
    let read = ModuleRead {
        module: module.name.clone(),
        identification,
        faults,
        settings,
    };
    (read, codes)
}
