//! Standard OBD-II: the first question to the whole car, and which unit offers which value. The
//! engine unit is part of every car, so a result without it is never called complete.

use crate::car::{self, Config, ENGINE, Elm, ElmError, Request};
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
        let answers = elm.first_request().map_err(|e| {
            let why = match &config.profile.obd_note {
                Some(note) if car::silent_car(source, &e) => format!("{e}. {note}"),
                _ => format!(
                    "{}. This protocol is not supported or the ignition is off",
                    config.explain(source, &e)
                ),
            };
            format!("the car did not answer on CAN 11-bit 500 kbit/s: {why}")
        })?;
        let mut units = BTreeMap::new();
        let mut first = Bitmaps::new();
        for (id, answer) in answers {
            let problem = match bitmap(answer) {
                Ok(bits) => {
                    first.insert(id, bits);
                    None
                }
                Err(e) => Some(format!("control unit {}: {e}", id)),
            };
            units.insert(id, problem);
        }
        if first.is_empty() {
            let problems: Vec<String> = units.into_values().flatten().collect();
            return Err(format!(
                "the car did not answer properly: {}",
                problems.join("; ")
            ));
        }
        let bitmaps = BTreeMap::from([(0x00, Ok(first))]);
        Ok(Obd {
            elm,
            units,
            bitmaps,
        })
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

    /// The units that offer a parameter.
    pub fn supporting(&mut self, pid: u8) -> Result<BTreeSet<CanId>, String> {
        let unknown = |why: String| format!("cannot tell whether it is supported: {why}");
        let mut base = 0u8;
        let mut maps = self.bitmaps(base).map_err(unknown)?;
        loop {
            let with = |wanted: u8| -> BTreeSet<CanId> {
                maps.iter()
                    .filter(|(_, bits)| car::bitmap_has(base, **bits, wanted))
                    .map(|(id, _)| *id)
                    .collect()
            };
            if pid <= base + 0x20 {
                return Ok(with(pid));
            }
            let expected = with(base + 0x20);
            if expected.is_empty() {
                return Ok(expected);
            }
            base += 0x20;
            maps = self.bitmaps(base).map_err(unknown)?;
            if let Some(id) = expected.iter().find(|id| !maps.contains_key(id)) {
                return Err(unknown(format!(
                    "control unit {} did not list its parameters",
                    id
                )));
            }
        }
    }
}
