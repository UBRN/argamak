//! The standard part of a full reading: which parameters each unit lists, and the answer to each of
//! them. A request that leaves the connection uncertain costs only its own answer: what comes after it
//! goes over a new connection. An answer that came damaged is asked for once more.

use super::super::report::Open;
use super::super::standard::Obd;
use crate::car::{Answers, Config, ENGINE, ElmError, GIVE_UP_AFTER, Request, bitmap_has, start};
use crate::knowledge::CanId;
use std::collections::{BTreeMap, BTreeSet};

/// After so many connections in a row that broke before anything came, the rest of a part is left.
const BROKEN: u8 = 3;
/// After so many connections the rest of a part is left also when something came in between: over
/// Bluetooth each one takes many seconds.
const CONNECTIONS: u8 = 6;
/// After so many failed tries to connect, one right after the other, nothing more is tried at all.
const UNREACHABLE: u8 = 2;

/// The services that list what they have, in ranges of 32.
#[derive(Clone, Copy)]
pub enum Service {
    Live,
    FreezeFrame,
    TestResults,
    VehicleInfo,
}

impl Service {
    fn request(self, id: u8) -> Request {
        match self {
            Service::Live => Request::current_data(id),
            Service::FreezeFrame => Request::freeze_frame(id),
            Service::TestResults => Request::test_results(id),
            Service::VehicleInfo => Request::vehicle_info(id),
        }
    }

    /// The bytes before the data. A test result has its monitor in every record, so there it is data.
    fn header(self, id: u8) -> usize {
        match self {
            Service::FreezeFrame => 3,
            Service::TestResults if !id.is_multiple_of(0x20) => 1,
            _ => 2,
        }
    }

    fn data(self, id: u8, answer: Result<Vec<u8>, ElmError>) -> Result<Vec<u8>, ElmError> {
        let data = answer?.get(self.header(id)..).map(<[u8]>::to_vec);
        data.ok_or(ElmError::Truncated)
    }
}

/// What each unit has to offer.
#[derive(Clone, Default)]
pub struct Listed {
    pub ids: BTreeMap<CanId, BTreeSet<u8>>,
    /// Units whose list is not whole, and why.
    pub problems: BTreeMap<CanId, String>,
}

/// One answer: the unit, what was asked, and the data or why there is none.
pub struct Answer {
    pub unit: CanId,
    pub id: u8,
    pub data: Result<Vec<u8>, String>,
}

/// Why a request has no answers at all.
struct Failed {
    reason: String,
    /// The answer came and was damaged on the way. The connection is not in doubt.
    damaged: bool,
}

impl Failed {
    fn new(reason: String) -> Failed {
        Failed {
            reason,
            damaged: false,
        }
    }
}

fn is_damaged(error: &ElmError) -> bool {
    matches!(
        error,
        ElmError::Truncated | ElmError::Garbled | ElmError::BufferFull
    )
}

/// The better one of two answers of each unit.
fn best(first: Answers, second: Answers) -> Answers {
    let mut found = second;
    for (unit, answer) in first {
        if answer.is_ok() || !found.contains_key(&unit) {
            found.insert(unit, answer);
        }
    }
    found
}

pub struct Talk<'a> {
    config: &'a Config,
    open: Open<'a>,
    obd: Option<Obd>,
    /// Connections in a row that broke before anything came.
    broken: u8,
    /// All connections of this part that broke.
    lost: u8,
    /// Failed tries to connect in a row.
    unreachable: u8,
    /// Why the last connection was not made or did not last.
    cause: String,
    silent: u32,
}

impl<'a> Talk<'a> {
    pub fn new(config: &'a Config, open: Open<'a>) -> Talk<'a> {
        Talk {
            config,
            open,
            obd: None,
            broken: 0,
            lost: 0,
            unreachable: 0,
            cause: String::new(),
            silent: 0,
        }
    }

    fn connect(&mut self) -> Result<Obd, String> {
        let tries = match (self.broken, self.lost, self.unreachable) {
            (_, _, UNREACHABLE..) => "could not be connected to again",
            (BROKEN.., _, _) | (_, CONNECTIONS.., _) => "lost the connection again and again",
            _ => {
                let obd = (self.open)().and_then(|link| {
                    let (elm, _) = start(link)?;
                    Obd::connect(self.config, elm)
                });
                match &obd {
                    Ok(_) => self.unreachable = 0,
                    Err(reason) => {
                        self.unreachable = self.unreachable.saturating_add(1);
                        self.cause.clone_from(reason);
                    }
                }
                return obd;
            }
        };
        Err(format!(
            "not tried: the car {tries}. The last time: {}",
            self.cause
        ))
    }

    fn ask(&mut self, request: &Request) -> Result<Answers, Failed> {
        if self.silent >= GIVE_UP_AFTER {
            return Err(Failed::new(format!(
                "not tried: {GIVE_UP_AFTER} requests in a row got no answer"
            )));
        }
        let mut obd = match self.obd.take() {
            Some(obd) => obd,
            None => self.connect().map_err(Failed::new)?,
        };
        let source = obd.elm.source();
        let answers = obd.elm.request(request);
        if answers
            .as_ref()
            .is_ok_and(|all| all.values().any(Result::is_ok))
        {
            self.broken = 0;
        }
        // One that is lost is dropped here, and nothing more is sent on it.
        match obd.elm.lost() {
            Some(cause) => {
                self.cause = cause.to_owned();
                self.broken = self.broken.saturating_add(1);
                self.lost = self.lost.saturating_add(1);
            }
            None => self.obd = Some(obd),
        }
        self.silent = match answers {
            Err(ElmError::NoData) => self.silent.saturating_add(1),
            _ => 0,
        };
        answers.map_err(|e| Failed {
            damaged: is_damaged(&e),
            reason: self.config.explain_later(source, &e),
        })
    }

    /// A list, asked for once more when a unit of `asked` gave none, or any unit a damaged one: everything
    /// of a part hangs on it.
    fn ask_list(&mut self, request: &Request, asked: &BTreeSet<CanId>) -> Result<Answers, String> {
        let first = self.ask(request);
        let settled = first.as_ref().is_ok_and(|answers| {
            let is_answer = |one: &Result<_, _>| matches!(one, Ok(_) | Err(ElmError::Negative(_)));
            asked.iter().all(|unit| answers.contains_key(unit)) && answers.values().all(is_answer)
        });
        if settled {
            return first.map_err(|failed| failed.reason);
        }
        match (first, self.ask(request)) {
            (Ok(first), Ok(second)) => Ok(best(first, second)),
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
            (Err(first), Err(_)) => Err(first.reason),
        }
    }

    /// Asks every unit what it has to offer. An error means that no unit said anything.
    pub fn list(&mut self, service: Service) -> Result<Listed, String> {
        (self.silent, self.broken, self.lost) = (0, 0, 0);
        let mut listed = Listed::default();
        // Without the engine unit it is not the whole car.
        let mut asked = BTreeSet::from([ENGINE]);
        let mut answers = self.ask_list(&service.request(0), &asked)?;
        asked.extend(answers.keys());
        let mut base = 0_u8;
        loop {
            let mut go_on = BTreeSet::new();
            for unit in asked {
                let answer = answers.remove(&unit).unwrap_or(Err(ElmError::NoData));
                let list = service
                    .data(base, answer)
                    .and_then(|data| <[u8; 4]>::try_from(data).map_err(|_| ElmError::Truncated));
                match list {
                    Ok(bits) => {
                        let ids = listed.ids.entry(unit).or_default();
                        let offered = (1..=32).filter_map(|offset| base.checked_add(offset));
                        let offered = offered.filter(|id| bitmap_has(base, bits, *id));
                        for id in offered {
                            // The last of a range says that there is another range.
                            match id.is_multiple_of(0x20) {
                                true => drop(go_on.insert(unit)),
                                false => drop(ids.insert(id)),
                            }
                        }
                    }
                    Err(e) => {
                        let what = format!("its list from {base:02X} on was not read: {e}");
                        listed.problems.insert(unit, what);
                    }
                }
            }
            let Some(next) = base.checked_add(0x20).filter(|_| !go_on.is_empty()) else {
                return Ok(listed);
            };
            (base, asked) = (next, go_on);
            answers = match self.ask_list(&service.request(base), &asked) {
                Ok(answers) => answers,
                Err(reason) => {
                    let what = format!("its list from {base:02X} on was not read: {reason}");
                    let problems = asked.into_iter().map(|unit| (unit, what.clone()));
                    listed.problems.extend(problems);
                    return Ok(listed);
                }
            };
        }
    }

    /// A value, asked for once more when it came damaged. One that broke the connection is not.
    fn ask_value(&mut self, request: &Request, units: &[CanId]) -> Result<Answers, String> {
        let first = self.ask(request);
        let damaged = match &first {
            Err(failed) => failed.damaged,
            Ok(answers) => {
                let mut of_units = units.iter().filter_map(|unit| answers.get(unit));
                of_units.any(|one| one.as_ref().is_err_and(is_damaged))
            }
        };
        if !damaged || self.obd.is_none() {
            return first.map_err(|failed| failed.reason);
        }
        match (first, self.ask(request)) {
            (Ok(first), Ok(second)) => Ok(best(first, second)),
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
            (Err(first), Err(_)) => Err(first.reason),
        }
    }

    /// Asks for everything that was listed and is wanted. Only the units that listed it count.
    pub fn collect(
        &mut self,
        service: Service,
        listed: &Listed,
        wanted: impl Fn(CanId, u8) -> bool,
    ) -> Vec<Answer> {
        let mut units: BTreeMap<u8, Vec<CanId>> = BTreeMap::new();
        for (&unit, ids) in &listed.ids {
            for &id in ids.iter().filter(|id| wanted(unit, **id)) {
                units.entry(id).or_default().push(unit);
            }
        }
        let mut found = Vec::new();
        for (id, units) in units {
            let mut answers = self.ask_value(&service.request(id), &units);
            for unit in units {
                let data = match &mut answers {
                    Ok(answers) => {
                        let answer = answers.remove(&unit).unwrap_or(Err(ElmError::NoData));
                        service.data(id, answer).map_err(|e| e.to_string())
                    }
                    Err(reason) => Err(reason.clone()),
                };
                found.push(Answer { unit, id, data });
            }
        }
        found
    }
}
