//! What the answers of a full reading mean, as far as that is known. The bytes always stay beside it.

use super::talk::{Answer, Listed};
use crate::car::{
    ElmError, Readiness, TestResult, VEHICLE_NUMBER, code_of_frame, info, is_vehicle_number,
    readiness, test_results, value_of,
};
use crate::common::hex;
use crate::knowledge::CanId;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
#[serde(untagged)]
pub enum Meaning {
    Value {
        name: &'static str,
        value: f64,
        unit: &'static str,
    },
    /// The code that made the car keep a freeze frame; `null` when it kept none.
    Code {
        frame_kept_for: Option<String>,
    },
    Light(Readiness),
    Tests {
        tests: Vec<TestResult>,
    },
    Info {
        name: &'static str,
        items: Vec<String>,
    },
}

/// What one unit answered to one request.
#[derive(Serialize)]
pub struct Reply {
    pub control_unit: String,
    /// What was asked for, two hex digits.
    pub id: String,
    pub raw: Option<String>,
    /// `null` when argamak does not know what the bytes mean.
    pub meaning: Option<Meaning>,
    /// Why there are no bytes, or why they could not be understood.
    pub reason: Option<String>,
}

pub type Meant = Result<Option<Meaning>, String>;

pub fn reply(answer: &Answer, meant: impl FnOnce(&[u8]) -> Meant) -> Reply {
    let (raw, meaning, reason) = match &answer.data {
        Err(reason) => (None, None, Some(reason.clone())),
        Ok(data) => match meant(data) {
            Ok(meaning) => (Some(hex(data)), meaning, None),
            Err(reason) => (Some(hex(data)), None, Some(reason)),
        },
    };
    Reply {
        control_unit: answer.unit.to_string(),
        id: hex(&[answer.id]),
        raw,
        meaning,
        reason,
    }
}

fn known<T>(found: Result<T, ElmError>, meaning: impl FnOnce(T) -> Meaning) -> Meant {
    let found = found.map(|found| Some(meaning(found)));
    found.map_err(|e| e.to_string())
}

pub fn light(data: &[u8]) -> Meant {
    known(readiness(data), Meaning::Light)
}

pub fn tests(monitor: u8, data: &[u8]) -> Meant {
    known(test_results(monitor, data), |tests| Meaning::Tests {
        tests,
    })
}

pub fn about(kind: u8, data: &[u8]) -> Meant {
    if kind == VEHICLE_NUMBER && !is_vehicle_number(data) {
        return Err(
            "this is not one vehicle number of 17 letters and digits, so it is not known whose car this is"
                .into(),
        );
    }
    let found = info(kind, data).map_err(|e| e.to_string())?;
    Ok(found.map(|(name, items)| Meaning::Info { name, items }))
}

pub fn frame_code(data: &[u8]) -> Meant {
    known(code_of_frame(data), |code| Meaning::Code {
        frame_kept_for: code,
    })
}

/// The wider ranges some units state for two of their values. Without them such a value would be a
/// believable wrong one.
#[derive(Default)]
pub struct Ranges {
    listed: Listed,
    stated: BTreeMap<(CanId, u8), Vec<u8>>,
}

impl Ranges {
    pub fn new(listed: Listed, answers: &[Answer]) -> Ranges {
        let data = |one: &Answer| Some(((one.unit, one.id), one.data.clone().ok()?));
        Ranges {
            listed,
            stated: answers.iter().filter_map(data).collect(),
        }
    }

    /// The range byte, 0 when the unit has none; `None` when that is not known.
    fn of(&self, unit: CanId, (id, length, at): (u8, usize, usize)) -> Option<u8> {
        if self.listed.problems.contains_key(&unit) {
            return None;
        }
        if !self.listed.ids.get(&unit)?.contains(&id) {
            return Some(0);
        }
        let stated = self.stated.get(&(unit, id))?;
        stated.get(at).copied().filter(|_| stated.len() == length)
    }

    pub fn value(&self, unit: CanId, id: u8, data: &[u8]) -> Meant {
        let Some(sensor) = value_of(id) else {
            return Ok(None);
        };
        let range = match sensor.range_parameter() {
            None => 0,
            Some(parameter) => self
                .of(unit, parameter)
                .ok_or("its scaling is unknown, so it is not worked out")?,
        };
        known(sensor.decode(data, range), |value| Meaning::Value {
            name: sensor.name,
            value: (value * 1000.0).round() / 1000.0,
            unit: sensor.unit,
        })
    }
}
