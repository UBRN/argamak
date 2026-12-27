//! Standard OBD-II: the first question to the whole car, and which unit offers which value. The
//! engine unit is part of every car, so a result without it is never called complete.

use crate::car::{self, Config, ENGINE, Elm, ElmError, Request};
use crate::common::Source;
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};

pub const ENGINE_SILENT: &str = "the engine unit 7E8 did not answer, so this is not the whole car";

/// Support bitmaps of one range, by control unit.
type Bitmaps = BTreeMap<CanId, [u8; 4]>;

/// A connection on which the car has answered the standard first request.
pub struct Obd {
    pub elm: Elm,
    /// Every unit that answered it, and what was wrong with its answer. These
    /// are the units a fault code list must hear from.
    pub units: BTreeMap<CanId, Option<String>>,
    /// Support bitmaps by their base parameter.
    bitmaps: BTreeMap<u8, Result<Bitmaps, String>>,
}

fn bitmap(answer: Result<Vec<u8>, ElmError>) -> Result<[u8; 4], ElmError> {
    let answer = answer?;
    let bits = answer.get(2..).unwrap_or_default();
    bits.try_into().map_err(|_| ElmError::Truncated)
}

impl Obd {
    pub fn connect(config: &Config, mut elm: Elm) -> Result<Obd, String> {
        let source = elm.source();
        let answers = elm
            .request(&Request::current_data(0x00))
            .map_err(|e| no_first_answer(config, source, &e))?;
        let mut units = BTreeMap::new();
        let mut first = Bitmaps::new();
        for (id, answer) in answers {
            let problem = match bitmap(answer) {
                Ok(bits) => {
                    first.insert(id, bits);
                    None
                }
                Err(e) => Some(e.to_string()),
            };
            units.insert(id, problem);
        }
        let whole = !first.is_empty();
        let obd = Obd {
            elm,
            units,
            bitmaps: BTreeMap::from([(0x00, Ok(first))]),
        };
        match whole {
            true => Ok(obd),
            false => Err(format!(
                "the car did not answer properly: {}",
                obd.problems().join("; ")
            )),
        }
    }

    fn bitmaps(&mut self, base: u8) -> Result<Bitmaps, String> {
        let elm = &mut self.elm;
        self.bitmaps
            .entry(base)
            .or_insert_with(|| {
                let answers = elm.request(&Request::current_data(base));
                let answers = answers.map_err(|e| e.to_string())?;
                Ok(answers
                    .into_iter()
                    .filter_map(|(id, answer)| Some((id, bitmap(answer).ok()?)))
                    .collect())
            })
            .clone()
    }

    /// Whether the engine unit has said nothing on this connection. Whatever
    /// others say then is not about the whole car.
    pub fn engine_is_silent(&self) -> bool {
        !self.elm.heard_from().contains(&ENGINE)
    }

    /// Which units offer a parameter, and of which that is not known.
    pub fn offered(&mut self, pid: u8) -> Offered {
        let mut unknown = self.unlisted();
        let mut base = 0u8;
        let mut maps = self.bitmaps(base).unwrap_or_default();
        loop {
            unknown.retain(|id, _| !maps.contains_key(id));
            let with = |wanted: u8| -> BTreeSet<CanId> {
                maps.iter()
                    .filter(|(_, bits)| car::bitmap_has(base, **bits, wanted))
                    .map(|(id, _)| *id)
                    .collect()
            };
            let last = pid <= base + 0x20;
            let units = with(if last { pid } else { base + 0x20 });
            if last || units.is_empty() {
                return Offered { units, unknown };
            }
            base += 0x20;
            let answered = self.bitmaps(base);
            let why = match &answered {
                Ok(_) => "it did not list its parameters",
                Err(reason) => reason,
            };
            unknown.extend(units.into_iter().map(|id| (id, why.to_owned())));
            maps = answered.unwrap_or_default();
        }
    }

    /// The units whose first list is not known, and why.
    fn unlisted(&self) -> BTreeMap<CanId, String> {
        let problems = self.units.iter();
        let mut unlisted: BTreeMap<CanId, String> = problems
            .filter_map(|(id, problem)| Some((*id, problem.clone()?)))
            .collect();
        if !self.units.contains_key(&ENGINE) {
            unlisted.insert(ENGINE, "it did not answer".into());
        }
        unlisted
    }

    /// What was wrong with the first answers, by unit.
    pub fn problems(&self) -> Vec<String> {
        let problems = self.units.iter();
        problems
            .filter_map(|(id, problem)| Some(by_unit(*id, problem.as_ref()?)))
            .collect()
    }
}

fn by_unit(id: CanId, problem: &str) -> String {
    format!("control unit {id}: {problem}")
}

/// Which units offer a value.
pub struct Offered {
    pub units: BTreeSet<CanId>,
    /// Units that may offer it too, and why that is not known.
    pub unknown: BTreeMap<CanId, String>,
}

impl Offered {
    /// Why nobody can say that the car does not offer the value, if that is so.
    pub fn doubt(&self) -> Option<String> {
        let reasons: Vec<String> = self
            .unknown
            .iter()
            .map(|(id, why)| by_unit(*id, why))
            .collect();
        (self.units.is_empty() && !reasons.is_empty()).then(|| {
            let reasons = reasons.join("; ");
            format!("cannot tell whether it is supported: {reasons}")
        })
    }
}

/// Why the first question to the whole car has no usable answer. Only silence says something about
/// the protocol or the ignition.
fn no_first_answer(config: &Config, source: Source, error: &ElmError) -> String {
    const PROTOCOL: &str = "CAN 11-bit 500 kbit/s";
    let silent = format!("the car did not answer on {PROTOCOL}: ");
    match (error, &config.profile.obd_note) {
        (ElmError::Dead(_), _) => format!("the car was not asked: {error}"),
        (_, Some(note)) if car::silent_car(source, error) => format!("{silent}{error}. {note}"),
        (ElmError::NoData | ElmError::UnableToConnect | ElmError::CanError, _) => format!(
            "{silent}{}. This protocol is not supported or the ignition is off",
            config.explain(source, error)
        ),
        _ => format!(
            "no usable answer from the car on {PROTOCOL}: {}",
            config.explain(source, error)
        ),
    }
}
