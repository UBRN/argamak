//! Live values, sampled several times.

use super::Stop;
use super::standard::{ENGINE_SILENT, Obd, listed_again};
use crate::car::{
    self, Config, ENGINE, ElmError, GIVE_UP_AFTER, Heard, Memory, Request, SENSORS, Sensor, Stray,
    answered_again, start_in,
};
use crate::common::Source;
use crate::knowledge::CanId;
use crate::link::Transport;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_SAMPLES: u32 = 100;

#[derive(Serialize)]
pub struct Reading {
    pub name: &'static str,
    pub unit: &'static str,
    /// "ok", "unsupported" or "error".
    pub state: &'static str,
    /// The control unit the numbers come from.
    pub control_unit: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub count: u32,
    pub failed: u32,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Live {
    pub source: Source,
    pub profile: String,
    pub samples: u32,
    pub readings: Vec<Reading>,
    /// Whether every reading came and nothing went wrong behind the last one. The notes say what did.
    pub complete: bool,
    pub notes: Vec<String>,
}

pub fn sensor_names() -> Vec<&'static str> {
    SENSORS.iter().map(|s| s.name).collect()
}

/// Checks what a client asked for, before anything is opened. An empty list of
/// names means all sensors.
pub fn plan_live(names: &[String], samples: u32) -> Result<Vec<&'static Sensor>, String> {
    if !(1..=MAX_SAMPLES).contains(&samples) {
        return Err(format!("samples must be between 1 and {MAX_SAMPLES}"));
    }
    if names.is_empty() {
        return Ok(SENSORS.iter().collect());
    }
    let mut found: Vec<&'static Sensor> = Vec::new();
    for name in names {
        let sensor = car::sensor(name)
            .ok_or_else(|| format!("unknown sensor; choose from: {}", sensor_names().join(", ")))?;
        if !found.iter().any(|s| s.pid == sensor.pid) {
            found.push(sensor);
        }
    }
    Ok(found)
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// One sensor while it is being sampled.
struct Sampling {
    sensor: &'static Sensor,
    state: &'static str,
    /// The units that listed this value: only their answers are used.
    units: BTreeSet<CanId>,
    /// Units that answered without having listed it.
    unlisted: BTreeSet<CanId>,
    /// Per unit: the wider range its values must be read with, 0 for none.
    ranges: BTreeMap<CanId, Result<u8, String>>,
    values: BTreeMap<CanId, Vec<f64>>,
    errors: BTreeMap<CanId, String>,
    /// Whether the car was asked for it at all.
    asked: bool,
    reason: Option<String>,
    /// Why sampling ended before the last reading.
    ended: Option<String>,
}

impl Sampling {
    fn prepare(obd: &mut Obd, sensor: &'static Sensor) -> Sampling {
        let mut sampling = Sampling {
            sensor,
            state: "ok",
            units: BTreeSet::new(),
            unlisted: BTreeSet::new(),
            ranges: BTreeMap::new(),
            values: BTreeMap::new(),
            errors: BTreeMap::new(),
            asked: false,
            reason: None,
            ended: None,
        };
        let offered = obd.offered(sensor.pid);
        if let Some(doubt) = offered.doubt() {
            sampling.state = "error";
            sampling.reason = Some(doubt);
        } else if offered.units.is_empty() {
            sampling.state = "unsupported";
            sampling.reason = Some("the car does not offer this value".into());
        } else {
            sampling.units = offered.units;
            sampling.read_ranges(obd);
        }
        sampling
    }

    fn read_ranges(&mut self, obd: &mut Obd) {
        let Some((pid, length, byte)) = self.sensor.range_parameter() else {
            return;
        };
        let offered = obd.offered(pid);
        let unknown = offered.unknown.into_iter();
        let unknown = unknown.map(|(id, why)| (id, Err(format!("its scaling is unknown: {why}"))));
        self.ranges.extend(unknown);
        if offered.units.is_empty() {
            return;
        }
        let answers = obd.elm.request(&Request::current_data(pid));
        for id in offered.units {
            let range = match answers.as_ref().map(|a| a.get(&id)) {
                Ok(Some(Ok(message))) => match message.get(2..) {
                    Some(data) if data.len() == length => data.get(byte).copied(),
                    _ => None,
                },
                _ => None,
            };
            let range = range.ok_or_else(|| "its scaling could not be read".to_owned());
            self.ranges.insert(id, range);
        }
    }

    /// One reading. `None` when nothing was asked, otherwise whether the car
    /// answered at all.
    fn sample(&mut self, config: &Config, obd: &mut Obd) -> Option<bool> {
        if self.state != "ok" {
            return None;
        }
        self.asked = true;
        let answers = match obd.elm.request(&Request::current_data(self.sensor.pid)) {
            Ok(answers) => answers,
            Err(e) => {
                self.reason = Some(config.explain_later(obd.elm.source(), &e));
                return Some(e != ElmError::NoData);
            }
        };
        for (id, answer) in answers {
            if !self.units.contains(&id) {
                self.unlisted.insert(id);
                continue;
            }
            let value = self
                .ranges
                .get(&id)
                .cloned()
                .unwrap_or(Ok(0))
                .and_then(|range| {
                    answer
                        .and_then(|m| self.sensor.decode(m.get(2..).unwrap_or_default(), range))
                        .map_err(|e| e.to_string())
                });
            match value {
                Ok(value) => self.values.entry(id).or_default().push(value),
                Err(e) => {
                    self.errors.insert(id, e);
                }
            }
        }
        Some(true)
    }

    /// Drops the numbers of a unit that answered once more when the question was over: nobody knows which
    /// of its answers is right. That goes for the value, for its scale, and for the lists that say whether
    /// the unit has such a value or such a scale at all. `there` are the units that answer.
    fn take_back(&mut self, strays: &[Stray], there: &BTreeSet<CanId>) {
        let again = |pid: u8, id: CanId| answered_again(strays, &Request::current_data(pid), id);
        let listed = |pid: u8, id: CanId| listed_again(strays, Request::current_data, id, pid);
        let why = || ElmError::Contradicted.to_string();
        if self.state == "unsupported" && there.iter().any(|id| listed(self.sensor.pid, *id)) {
            self.state = "error";
            self.reason = Some(format!("cannot tell whether it is supported: {}", why()));
        }
        let scale = self.sensor.range_parameter().map(|(pid, ..)| pid);
        for &id in &self.units {
            let scaled = scale.is_some_and(|pid| again(pid, id) || listed(pid, id));
            if (again(self.sensor.pid, id) || scaled) && self.values.remove(&id).is_some() {
                self.errors.insert(id, why());
                self.ended = Some(why());
            }
        }
    }

    /// Notes which other units had to do with the value, when the numbers are those of `chosen`.
    fn note_units(&self, chosen: Option<CanId>, notes: &mut Vec<String>) {
        let name = self.sensor.name;
        let answered = self.values.len();
        if let Some(id) = chosen.filter(|_| answered > 1) {
            notes.push(format!(
                "{name}: {answered} control units answered; the values are those of {id}"
            ));
        }
        for id in &self.unlisted {
            notes.push(format!(
                "{name}: control unit {id} answered without listing this value; not used"
            ));
        }
        if self.asked && chosen != Some(ENGINE) && self.units.contains(&ENGINE) {
            let why = self.errors.get(&ENGINE).map_or("no answer", String::as_str);
            notes.push(format!("{name}: the engine unit 7E8 gave no value: {why}"));
        }
    }

    /// The numbers of one unit only: the engine unit's if it gave any.
    fn finish(mut self, samples: u32, notes: &mut Vec<String>) -> Reading {
        let chosen = match self.values.contains_key(&ENGINE) {
            true => Some(ENGINE),
            false => self.values.keys().next().copied(),
        };
        self.note_units(chosen, notes);
        let values = chosen
            .and_then(|id| self.values.remove(&id))
            .unwrap_or_default();
        let count = values.len() as u32;
        if self.state == "ok" && count == 0 {
            self.state = "error";
        }
        let failed = match self.state {
            "ok" => samples.saturating_sub(count),
            "error" => samples,
            _ => 0,
        };
        if failed > 0 {
            let of_unit = self.errors.remove(&chosen.unwrap_or(ENGINE));
            let reason = self
                .ended
                .take()
                .or(of_unit)
                .or(self.reason)
                .or_else(|| self.errors.pop_first().map(|(_, error)| error));
            self.reason = reason.or_else(|| Some("the control unit did not answer".into()));
        }
        Reading {
            name: self.sensor.name,
            unit: self.sensor.unit,
            state: self.state,
            control_unit: chosen.map(|id| id.to_string()),
            min: values.iter().copied().reduce(f64::min).map(round),
            max: values.iter().copied().reduce(f64::max).map(round),
            mean: (count > 0).then(|| round(values.iter().sum::<f64>() / f64::from(count))),
            count,
            failed,
            reason: self.reason.filter(|_| failed > 0 || self.state != "ok"),
        }
    }
}

/// Reads until every sample is taken, the car stops answering, or `stop` gives
/// a reason. Returns that reason, if it ended early.
fn take_samples(
    config: &Config,
    obd: &mut Obd,
    sampling: &mut [Sampling],
    samples: u32,
    stop: Option<&Stop>,
) -> Option<String> {
    let mut silent = 0_u32;
    for _ in 0..samples {
        for one in sampling.iter_mut() {
            if let Some(reason) = stop.and_then(|stop| stop()) {
                return Some(reason.into());
            }
            match one.sample(config, obd) {
                Some(true) => silent = 0,
                Some(false) => silent = silent.saturating_add(1),
                None => {}
            }
            // Nothing more can be sent, and what comes next would hide why.
            if let Some(cause) = obd.elm.lost() {
                return Some(cause.to_owned());
            }
            if silent >= GIVE_UP_AFTER {
                return Some(format!(
                    "the car stopped answering: {GIVE_UP_AFTER} requests in a row got no answer"
                ));
            }
        }
    }
    None
}

pub fn live(
    config: &Config,
    transport: Box<dyn Transport>,
    names: &[String],
    samples: u32,
) -> Result<Live, String> {
    live_until(config, transport, names, samples, None)
}

/// [`live`] that `stop` can end early.
pub fn live_until(
    config: &Config,
    transport: Box<dyn Transport>,
    names: &[String],
    samples: u32,
    stop: Option<Stop>,
) -> Result<Live, String> {
    let memory = Memory::default();
    let sampled = sample(config, transport, names, samples, stop, &memory)?;
    Ok(sampled.judged(&memory.heard()))
}

/// What was sampled. As with the fault codes, what it is worth depends on everything the command hears.
pub(super) struct Sampled {
    source: Source,
    profile: String,
    samples: u32,
    sampling: Vec<Sampling>,
    /// What went wrong behind the last answer.
    pub ended: Option<String>,
    /// Whether every sample was asked for.
    all_asked: bool,
    notes: Vec<String>,
}

/// Samples as one step of a longer command, which judges it at its end.
pub(super) fn sample(
    config: &Config,
    transport: Box<dyn Transport>,
    names: &[String],
    samples: u32,
    stop: Option<Stop>,
    memory: &Memory,
) -> Result<Sampled, String> {
    let sensors = plan_live(names, samples)?;
    let (elm, _) = start_in(transport, memory)?;
    let source = elm.source();
    let mut obd = Obd::connect(config, elm)?;
    let mut sampling: Vec<Sampling> = sensors
        .into_iter()
        .map(|sensor| Sampling::prepare(&mut obd, sensor))
        .collect();
    let ended = take_samples(config, &mut obd, &mut sampling, samples, stop.as_ref());
    let behind = obd.elm.end();
    let mut notes = config.notes(source);
    notes.extend(behind.clone());
    if obd.engine_is_silent() {
        notes.push(ENGINE_SILENT.into());
    }
    notes.extend(obd.problems());
    let all_asked = ended.is_none();
    if let Some(reason) = ended {
        notes.push(format!("sampling ended early: {reason}"));
        // A value that could not be asked for has a reason of its own.
        for one in sampling.iter_mut().filter(|one| one.state == "ok") {
            one.ended = Some(reason.clone());
        }
    }
    Ok(Sampled {
        source,
        profile: config.profile.id.clone(),
        samples,
        sampling,
        ended: behind,
        all_asked,
        notes,
    })
}

impl Sampled {
    pub fn judged(mut self, heard: &Heard) -> Live {
        let finish = |mut one: Sampling| {
            one.take_back(&heard.strays, &heard.units);
            one.finish(self.samples, &mut self.notes)
        };
        let readings: Vec<Reading> = self.sampling.into_iter().map(finish).collect();
        let is_whole = |one: &Reading| one.state != "error" && one.failed == 0;
        Live {
            source: self.source,
            profile: self.profile,
            samples: self.samples,
            complete: self.all_asked && self.ended.is_none() && readings.iter().all(is_whole),
            readings,
            notes: self.notes,
        }
    }
}
