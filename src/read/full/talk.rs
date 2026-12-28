//! The standard part of a full reading: which parameters each unit lists, and the answer to each of
//! them. A request that leaves the connection uncertain costs only its own answer: what comes after it
//! goes over a new connection.

use super::super::report::Open;
use super::super::standard::{Obd, Tries};
use crate::car::{
    Answers, Config, ENGINE, ElmError, GIVE_UP_AFTER, Memory, Question, Request, bitmap_has,
};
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
    pub fn request(self, id: u8) -> Request {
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
#[derive(Clone)]
pub struct Answer {
    pub unit: CanId,
    pub id: u8,
    pub data: Result<Vec<u8>, String>,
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
    /// The tries to connect, with those before this. `cause` is also why a connection did not last.
    tries: Tries,
    silent: u32,
    memory: &'a Memory,
    /// What the last question has used up. `None` when it was not even sent.
    question: Option<Question>,
}

impl<'a> Talk<'a> {
    pub fn new(config: &'a Config, open: Open<'a>, memory: &'a Memory, tries: Tries) -> Talk<'a> {
        Talk {
            config,
            open,
            obd: None,
            broken: 0,
            lost: 0,
            tries,
            silent: 0,
            memory,
            question: None,
        }
    }

    fn connect(&mut self) -> Result<Obd, String> {
        let tries = match (self.broken, self.lost, self.tries.failed) {
            (_, _, UNREACHABLE..) => "could not be connected to again",
            (BROKEN.., _, _) | (_, CONNECTIONS.., _) => "lost the connection again and again",
            _ => {
                return self
                    .tries
                    .connect(self.config, &mut *self.open, self.memory);
            }
        };
        Err(format!(
            "not tried: the car {tries}. The last time: {}",
            self.tries.cause
        ))
    }

    fn ask(&mut self, request: &Request) -> Result<Answers, String> {
        self.question = None;
        self.go_on(request)
    }

    /// Asks within the last question, also over a new connection: its limit holds for all of it.
    fn go_on(&mut self, request: &Request) -> Result<Answers, String> {
        if self.silent >= GIVE_UP_AFTER {
            return Err(format!(
                "not tried: {GIVE_UP_AFTER} requests in a row got no answer"
            ));
        }
        let mut obd = match self.obd.take() {
            Some(obd) => obd,
            None => self.connect()?,
        };
        let source = obd.elm.source();
        let answers = match self.question {
            None => Some(obd.elm.request(request)),
            Some(question) => obd.elm.request_again(question, request),
        };
        let Some(answers) = answers else {
            self.obd = Some(obd);
            return Err("not asked again: the limit of one question is reached".into());
        };
        self.question = Some(obd.elm.question());
        if answers
            .as_ref()
            .is_ok_and(|all| all.values().any(Result::is_ok))
        {
            self.broken = 0;
        }
        // Nothing more is sent on one that is lost. It goes here, and what it still says is kept.
        match obd.elm.lost() {
            Some(cause) => {
                self.tries.cause = cause.to_owned();
                self.broken = self.broken.saturating_add(1);
                self.lost = self.lost.saturating_add(1);
            }
            None => self.obd = Some(obd),
        }
        self.silent = match answers {
            Err(ElmError::NoData) => self.silent.saturating_add(1),
            _ => 0,
        };
        answers.map_err(|e| self.config.explain_later(source, &e))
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
            return first;
        }
        match (first, self.go_on(request)) {
            (Ok(first), Ok(second)) => Ok(best(first, second)),
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
            (Err(first), Err(_)) => Err(first),
        }
    }

    /// Begins another part: what makes a part end early is counted for each alone.
    pub fn begin_part(&mut self) {
        (self.silent, self.broken, self.lost) = (0, 0, 0);
    }

    /// Asks every unit what it has to offer. An error means that no unit said anything.
    pub fn list(&mut self, service: Service) -> Result<Listed, String> {
        self.begin_part();
        let mut listed = Listed::default();
        // Without the engine unit it is not the whole car.
        let mut asked = BTreeSet::from([ENGINE]);
        if let Service::Live = service {
            // Every unit has answered this one before, at the start of a connection.
            let units = self.memory.units().into_iter();
            asked.extend(units.filter(|unit| unit.is_obd_answer()));
        }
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

    /// Asks for everything that was listed and is wanted. Only the units that listed it count; what others
    /// answered as well is given apart.
    pub fn collect(
        &mut self,
        service: Service,
        listed: &Listed,
        wanted: impl Fn(CanId, u8) -> bool,
    ) -> (Vec<Answer>, Vec<Answer>) {
        let mut units: BTreeMap<u8, Vec<CanId>> = BTreeMap::new();
        for (&unit, ids) in &listed.ids {
            for &id in ids.iter().filter(|id| wanted(unit, **id)) {
                units.entry(id).or_default().push(unit);
            }
        }
        let (mut found, mut unlisted) = (Vec::new(), Vec::new());
        for (id, units) in units {
            let mut answers = self.ask(&service.request(id));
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
            for (unit, answer) in answers.into_iter().flatten() {
                let data = service.data(id, answer).map_err(|e| e.to_string());
                unlisted.push(Answer { unit, id, data });
            }
        }
        (found, unlisted)
    }
}
