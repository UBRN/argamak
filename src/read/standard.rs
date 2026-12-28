//! Standard OBD-II: the first question to the whole car, and which unit offers which value. The
//! engine unit is part of every car, so a result without it is never called complete.

use super::report::Open;
use crate::car::{
    self, Answers, Config, ENGINE, Elm, ElmError, Memory, Question, Request, Stray, answered_again,
    start_in,
};
use crate::common::Source;
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};

pub const ENGINE_SILENT: &str = "the engine unit 7E8 did not answer, so this is not the whole car";

/// Support bitmaps of one range, by control unit.
type Bitmaps = BTreeMap<CanId, [u8; 4]>;

/// What came for one range: the bitmaps, and why a unit's answer is not one.
#[derive(Clone, Default)]
struct Listed {
    maps: Bitmaps,
    unread: BTreeMap<CanId, String>,
}

impl Listed {
    fn new(answers: Answers) -> Listed {
        let mut listed = Listed::default();
        for (id, answer) in answers {
            match bitmap(answer) {
                Ok(bits) => drop(listed.maps.insert(id, bits)),
                Err(e) => drop(listed.unread.insert(id, e.to_string())),
            }
        }
        listed
    }
}

/// Whether a list that says if this unit offers `id` came once more when nobody asked for it. Then it is not
/// known what it offers, nor what hangs on that. `list` gives the request for the list behind a parameter.
pub fn listed_again(strays: &[Stray], list: impl Fn(u8) -> Request, unit: CanId, id: u8) -> bool {
    let mut lists = (0..id).step_by(0x20);
    lists.any(|base| answered_again(strays, &list(base), unit))
}

/// A connection on which the car has answered the standard first request.
pub struct Obd {
    pub elm: Elm,
    /// Every unit that answered it, and what was wrong with its answer. These
    /// are the units a fault code list must hear from.
    pub units: BTreeMap<CanId, Option<String>>,
    /// What was listed, by the parameter before each range.
    listed: BTreeMap<u8, Result<Listed, String>>,
}

/// How the last tries to connect went. One count holds for everything that a command asks the whole car.
#[derive(Clone, Default)]
pub struct Tries {
    /// How many have failed, one right after the other.
    pub failed: u8,
    /// What went wrong last.
    pub cause: String,
}

impl Tries {
    /// Makes a connection on which the car has answered.
    pub fn connect(&mut self, config: &Config, open: Open, memory: &Memory) -> Result<Obd, String> {
        let obd = open().and_then(|link| Obd::connect(config, start_in(link, memory)?.0));
        match &obd {
            Ok(_) => self.failed = 0,
            Err(reason) => {
                self.failed = self.failed.saturating_add(1);
                self.cause.clone_from(reason);
            }
        }
        obd
    }
}

fn bitmap(answer: Result<Vec<u8>, ElmError>) -> Result<[u8; 4], ElmError> {
    let answer = answer?;
    let bits = answer.get(2..).unwrap_or_default();
    bits.try_into().map_err(|_| ElmError::Truncated)
}

impl Obd {
    pub fn connect(config: &Config, elm: Elm) -> Result<Obd, String> {
        Obd::connect_within(config, elm, &mut None)
    }

    /// The same within the question that another connection has begun, if one has: one limit holds for both.
    pub fn connect_within(
        config: &Config,
        mut elm: Elm,
        question: &mut Option<Question>,
    ) -> Result<Obd, String> {
        let source = elm.source();
        let first = Request::current_data(0x00);
        let answers = match *question {
            None => elm.request(&first),
            Some(begun) => elm
                .request_again(begun, &first)
                .ok_or("not asked again: the limit of one question is reached")?,
        };
        *question = Some(elm.question());
        let answers = answers.map_err(|e| no_first_answer(config, source, &e))?;
        let first = Listed::new(answers);
        let good = first.maps.keys().map(|id| (*id, None));
        let bad = first
            .unread
            .iter()
            .map(|(id, why)| (*id, Some(why.clone())));
        let units = good.chain(bad).collect();
        let whole = !first.maps.is_empty();
        let obd = Obd {
            elm,
            units,
            listed: BTreeMap::from([(0x00, Ok(first))]),
        };
        match whole {
            true => Ok(obd),
            false => Err(format!(
                "the car did not answer properly: {}",
                obd.problems().join("; ")
            )),
        }
    }

    fn listed(&mut self, base: u8) -> Result<Listed, String> {
        let elm = &mut self.elm;
        self.listed
            .entry(base)
            .or_insert_with(|| {
                let answers = elm.request(&Request::current_data(base));
                Ok(Listed::new(answers.map_err(|e| e.to_string())?))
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
        // The first range is always there: without it there is no connection.
        let mut maps = self.listed(base).unwrap_or_default().maps;
        loop {
            unknown.retain(|id, _| !maps.contains_key(id));
            let with = |wanted: u8| -> BTreeSet<CanId> {
                maps.iter()
                    .filter(|(_, bits)| car::bitmap_has(base, **bits, wanted))
                    .map(|(id, _)| *id)
                    .collect()
            };
            let next = base.saturating_add(0x20);
            let last = pid <= next;
            let units = with(if last { pid } else { next });
            if last || units.is_empty() {
                return Offered { units, unknown };
            }
            base = next;
            let answered = self.listed(base);
            let why = |id: CanId| match &answered {
                Ok(listed) => match listed.unread.get(&id) {
                    Some(reason) => format!("it did not list its parameters: {reason}"),
                    None => "it did not list its parameters".to_owned(),
                },
                Err(reason) => reason.clone(),
            };
            unknown.extend(units.into_iter().map(|id| (id, why(id))));
            maps = answered.unwrap_or_default().maps;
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
