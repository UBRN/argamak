//! The five parts that every car has in the same form. The answers are kept as they came, and what they mean
//! is worked out from them anew whenever something more was heard: an answer that its unit gave once more
//! later is not believed, and neither is what hangs on it.

use super::super::standard::listed_again;
use super::file::{FullRead, Part};
use super::joined;
use super::meaning::{self, Meant, Ranges, Reply};
use super::talk::{Answer, Listed, Service, Talk};
use crate::car::{
    ElmError, Heard, VEHICLE_NUMBER, answered_again, code_of_frame, is_vehicle_number, readiness,
};
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};

const LIGHT: u8 = 0x01;
const FRAME_CODE: u8 = 0x02;
const DIFFERENT_NUMBERS: &str = "the control units give different vehicle numbers";

/// What was read so far. `None` stands for what the reading did not get to.
#[derive(Default)]
pub struct Standard {
    light: Option<Asked>,
    live: Option<Asked>,
    frame: Option<Asked>,
    vehicle: Option<Asked>,
    tests: Option<Asked>,
}

/// What one service has to offer, and the answers.
#[derive(Clone)]
struct Asked {
    service: Service,
    listed: Result<Listed, String>,
    answers: Vec<Answer>,
    /// What units answered that had not listed it. It is no measurement, but it can contradict one.
    unlisted: Vec<Answer>,
}

impl Asked {
    fn new(
        talk: &mut Talk,
        service: Service,
        listed: Result<Listed, String>,
        wanted: impl Fn(CanId, u8) -> bool,
    ) -> Asked {
        let mut asked = Asked {
            service,
            listed,
            answers: Vec::new(),
            unlisted: Vec::new(),
        };
        asked.ask(talk, wanted);
        asked
    }

    fn all(talk: &mut Talk, service: Service) -> Asked {
        let listed = talk.list(service);
        Asked::new(talk, service, listed, |_, _| true)
    }

    fn ask(&mut self, talk: &mut Talk, wanted: impl Fn(CanId, u8) -> bool) {
        if let Ok(listed) = &self.listed {
            let (answers, unlisted) = talk.collect(self.service, listed, wanted);
            self.answers.extend(answers);
            self.unlisted.extend(unlisted);
        }
    }

    /// The units that gave a code for their freeze frame, or that said that they keep none.
    fn with_frame(&self, kept: bool) -> Vec<CanId> {
        let is = |one: &&Answer| {
            let code = one.data.as_ref().ok().map(|data| code_of_frame(data));
            one.id == FRAME_CODE && matches!(code, Some(Ok(code)) if code.is_some() == kept)
        };
        self.answers.iter().filter(is).map(|one| one.unit).collect()
    }

    /// The same without what was answered once more when the question was over.
    fn by_now(&self, heard: &Heard) -> Asked {
        let mut now = self.clone();
        let list = |id: u8| self.service.request(id);
        let why = || ElmError::Contradicted.to_string();
        if let Ok(listed) = &mut now.listed {
            for &unit in &heard.units {
                if listed_again(&heard.strays, list, unit, u8::MAX) {
                    let problem = format!("its list is not known: {}", why());
                    listed.problems.entry(unit).or_insert(problem);
                }
            }
        }
        for one in now.answers.iter_mut().filter(|one| one.data.is_ok()) {
            if answered_again(&heard.strays, &list(one.id), one.unit) {
                one.data = Err(why());
            }
        }
        now
    }

    /// The answers with their meaning. What was not listed whole or not answered makes the part incomplete.
    fn part(self, meant: impl Fn(&Answer, &[u8]) -> Meant) -> Part<Vec<Reply>> {
        let listed = match self.listed {
            Ok(listed) => listed,
            Err(reason) => return Part::not_read(reason),
        };
        let reply = |one: &Answer| meaning::reply(one, |data| meant(one, data));
        let replies: Vec<Reply> = self.answers.iter().map(reply).collect();
        let units = listed.problems.iter();
        let units = units.map(|(unit, why)| format!("control unit {unit}: {why}"));
        let failed = replies.iter().filter(|one| one.reason.is_some()).count();
        let failed = (failed > 0)
            .then(|| format!("{failed} of {} have a reason of their own", replies.len()));
        let missing = joined(units.chain(failed));
        match (replies.is_empty(), missing) {
            (true, None) => Part::not_offered("no control unit has any".into()),
            (true, Some(missing)) => Part::not_read(missing),
            (false, missing) => Part::new(Ok(replies), |_| missing),
        }
    }
}

type Step = fn(&mut Standard, &mut Talk);

impl Standard {
    /// What is read, in this order. Each step gives one part.
    pub const STEPS: [Step; 5] = [
        |parts, talk| {
            let listed = talk.list(Service::Live);
            let light = Asked::new(talk, Service::Live, listed, |_, id| id == LIGHT);
            parts.light = Some(light);
        },
        |parts, talk| {
            talk.begin_part();
            let listed = match &parts.light {
                Some(light) => light.listed.clone(),
                None => talk.list(Service::Live),
            };
            let live = Asked::new(talk, Service::Live, listed, |_, id| id != LIGHT);
            parts.live = Some(live);
        },
        |parts, talk| {
            let listed = talk.list(Service::FreezeFrame);
            let listed = listed.map_err(|reason| {
                format!("{reason}. Many cars keep no freeze frame while no fault is stored")
            });
            let mut frame =
                Asked::new(talk, Service::FreezeFrame, listed, |_, id| id == FRAME_CODE);
            // Without a code there is no frame, and what comes then are zeros and not values.
            let empty = frame.with_frame(false);
            frame.ask(talk, |unit, id| id != FRAME_CODE && !empty.contains(&unit));
            parts.frame = Some(frame);
        },
        |parts, talk| parts.vehicle = Some(Asked::all(talk, Service::VehicleInfo)),
        |parts, talk| parts.tests = Some(Asked::all(talk, Service::TestResults)),
    ];

    /// How many stored codes each unit counts beside its warning light, as far as that is known by now.
    pub fn counts(&self, heard: &Heard) -> BTreeMap<CanId, u8> {
        let light = self.light.iter().map(|light| light.by_now(heard));
        let count = |one: Answer| Some((one.unit, readiness(&one.data.ok()?).ok()?.codes));
        light
            .flat_map(|light| light.answers.into_iter().chain(light.unlisted))
            .filter_map(count)
            .collect()
    }

    /// Puts down what each part is worth by now.
    pub fn judge(&self, full: &mut FullRead, heard: &Heard) {
        let by_now = |asked: &Option<Asked>| asked.as_ref().map(|asked| asked.by_now(heard));
        if let Some(light) = by_now(&self.light) {
            full.warning_light = light.part(|_, data| meaning::light(data));
        }
        let live = by_now(&self.live);
        // The scale of a value is among the live values, also for what was kept with a code.
        let ranges = live.as_ref().and_then(|live| {
            let listed = live.listed.clone().ok()?;
            Some(Ranges::new(listed, &live.answers))
        });
        let ranges = ranges.unwrap_or_default();
        let value = |one: &Answer, data: &[u8]| ranges.value(one.unit, one.id, data);
        if let Some(live) = live {
            full.live = live.part(value);
        }
        if let Some(frame) = by_now(&self.frame) {
            let kept = frame.with_frame(true);
            full.freeze_frame = frame.part(|one, data| match one.id {
                FRAME_CODE => meaning::frame_code(data),
                _ if kept.contains(&one.unit) => value(one, data),
                _ => {
                    Err("it is not known whether a frame was kept, so this may be no value".into())
                }
            });
        }
        if let Some(vehicle) = by_now(&self.vehicle) {
            let numbers = vehicle.answers.iter().chain(&vehicle.unlisted);
            let numbers = numbers.filter(|one| one.id == VEHICLE_NUMBER);
            let numbers = numbers.filter_map(|one| one.data.clone().ok());
            let numbers: BTreeSet<Vec<u8>> = numbers.filter(|one| is_vehicle_number(one)).collect();
            let differ = numbers.len() > 1;
            full.vehicle = vehicle.part(|one, data| match numbers.contains(data) {
                true if differ && one.id == VEHICLE_NUMBER => Err(format!(
                    "{DIFFERENT_NUMBERS}, so it is not known whose car this is"
                )),
                _ => meaning::about(one.id, data),
            });
            if let Some(reason) = full.vehicle.reason.as_mut().filter(|_| differ) {
                reason.push_str(&format!("; {DIFFERENT_NUMBERS}"));
            }
        }
        if let Some(tests) = by_now(&self.tests) {
            full.test_results = tests.part(|one, data| meaning::tests(one.id, data));
        }
    }
}
