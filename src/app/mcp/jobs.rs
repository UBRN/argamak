//! What each tool does. The arguments are checked in full before anything is opened, and a call that
//! the client gave up sends nothing more.

use super::signals;
use crate::app::{Start, changing};
use crate::car::Config;
use crate::common::{Source, parse_zone_id};
use crate::link::{Line, Transport};
use crate::read::{self, CodeList, Limit, Stop};
use rmcp::ErrorData;
use rmcp::model::JsonObject;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::io;
use std::time::{Duration, Instant};

/// Clients give up on a call after a minute or so. A long read ends before that
/// and returns what it has.
const TIME_LIMIT: Duration = Duration::from_secs(45);

/// Clients cut results of about 50,000 characters. This much of one is for
/// zones; the rest is for what surrounds them.
const ZONE_CHARACTERS: usize = 40_000;

/// Ends a long read on a signal, or when its time is used up.
fn stop_in_time() -> Stop {
    let started = Instant::now();
    Box::new(move || match () {
        () if signals::received() => Some("the server is shutting down"),
        () if started.elapsed() >= TIME_LIMIT => Some("the time for one call is used up"),
        () => None,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiveArguments {
    #[serde(default)]
    sensors: Vec<String>,
    samples: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneArguments {
    module: String,
    zone: Option<String>,
    from: Option<String>,
    #[serde(default)]
    special_session: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanArguments {
    module: String,
    zone: String,
    setting: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArguments {
    plan: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FaultArguments {
    module: Option<String>,
    #[serde(default)]
    special_session: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleArguments {
    module: String,
    #[serde(default)]
    special_session: bool,
}

/// Reads the arguments. A client's values are never repeated in the error.
fn parse<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, ErrorData> {
    let arguments = arguments.unwrap_or_default();
    let invalid = || ErrorData::invalid_params("invalid arguments; see the tool's schema", None);
    // Left out and null are different: the schema has no null.
    if arguments.values().any(Value::is_null) {
        return Err(invalid());
    }
    serde_json::from_value(Value::Object(arguments)).map_err(|_| invalid())
}

/// The tool result as JSON, and whether nothing at all could be read.
fn answer<T: serde::Serialize>(
    result: Result<T, String>,
    nothing: impl FnOnce(&T) -> bool,
) -> Result<(Value, bool), String> {
    let result = result?;
    let failed = nothing(&result);
    let value = serde_json::to_value(result).map_err(|e| e.to_string())?;
    Ok((value, failed))
}

/// Whether nobody learns anything from a list. One that is not whole can still hold codes.
fn says_nothing(list: &CodeList) -> bool {
    list.codes.is_none() && list.seen_once.is_empty()
}

pub type Cancelled = Box<dyn Fn() -> bool + Send>;
pub type Work = Box<dyn FnOnce(&Start, Cancelled) -> Result<(Value, bool), String> + Send>;

pub struct Job {
    pub uses_car: bool,
    pub work: Work,
}

pub fn car_job(
    work: impl FnOnce(&Config, Cancelled) -> Result<(Value, bool), String> + Send + 'static,
) -> Job {
    Job {
        uses_car: true,
        work: Box::new(move |start, cancelled| work(&start.config, cancelled)),
    }
}

/// A job that sends nothing to a car.
fn local_job(work: impl FnOnce(&Start) -> Result<(Value, bool), String> + Send + 'static) -> Job {
    Job {
        uses_car: false,
        work: Box::new(move |start, _| work(start)),
    }
}

/// A connection that writes nothing more once the call has been cancelled.
pub struct Stoppable {
    car: Box<dyn Transport>,
    cancelled: Cancelled,
}

impl Stoppable {
    pub fn new(
        car: Box<dyn Transport>,
        cancelled: impl Fn() -> bool + Send + 'static,
    ) -> Stoppable {
        Stoppable {
            car,
            cancelled: Box::new(cancelled),
        }
    }
}

impl Transport for Stoppable {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        if (self.cancelled)() {
            return Err(io::Error::other("the call was cancelled"));
        }
        self.car.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.car.receive(timeout)
    }
    fn source(&self) -> Source {
        self.car.source()
    }
}

fn open(config: &Config, cancelled: Cancelled) -> Result<Box<dyn Transport>, String> {
    // Opening a port already touches the adapter.
    if cancelled() {
        return Err("the call was cancelled".into());
    }
    if signals::received() {
        return Err("the server is shutting down".into());
    }
    Ok(Box::new(Stoppable::new(config.target.open()?, cancelled)))
}

/// The settings of one call. A yes to the extended session counts for this unit and this call, so it is
/// never kept.
fn for_call(config: &Config, module: &str, special_session: bool) -> Result<Config, String> {
    let mut config = config.clone();
    if special_session {
        config.allow_special_session(module)?;
    }
    Ok(config)
}

/// Arguments are checked in full before anything is opened.
pub fn job(name: &str, arguments: Option<JsonObject>) -> Result<Job, ErrorData> {
    Ok(match name {
        "list_profiles" => {
            parse::<NoArguments>(arguments)?;
            local_job(|start| answer(read::profiles(&start.config), |_| false))
        }
        "list_ports" => {
            parse::<NoArguments>(arguments)?;
            // Serial ports only: no tool starts a Bluetooth scan.
            local_job(|start| answer(read::ports(&start.config, false), |_| false))
        }
        "status" => {
            parse::<NoArguments>(arguments)?;
            car_job(|config, cancelled| {
                let status = open(config, cancelled).and_then(|car| read::status(config, car));
                answer(status, |_| false)
            })
        }
        "read_faults" => match parse(arguments)? {
            FaultArguments {
                module: None,
                special_session,
            } => car_job(move |config, cancelled| {
                if special_session {
                    return Err("special_session is for one unit: name the module".into());
                }
                let faults = open(config, cancelled).and_then(|car| read::faults(config, car));
                answer(faults, |f| {
                    [&f.stored, &f.pending, &f.permanent]
                        .into_iter()
                        .all(says_nothing)
                })
            }),
            FaultArguments {
                module: Some(module),
                special_session,
            } => car_job(move |config, cancelled| {
                let config = &for_call(config, &module, special_session)?;
                read::plan_faults(config, &module)?;
                let faults = open(config, cancelled)
                    .and_then(|car| read::module_faults(config, car, &module));
                answer(faults, |f| f.codes.is_none() && f.seen_once.is_empty())
            }),
        },
        "identify" => {
            let args: ModuleArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                let config = &for_call(config, &args.module, args.special_session)?;
                read::plan_identify(config, &args.module)?;
                let found = open(config, cancelled)
                    .and_then(|car| read::identify(config, car, &args.module, false));
                answer(found, |f| f.identifiers.iter().all(|i| !i.ok))
            })
        }
        "read_live" => {
            let args: LiveArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                let samples = args.samples.unwrap_or(1);
                read::plan_live(&args.sensors, samples)?;
                let live = open(config, cancelled).and_then(|car| {
                    let stop = Some(stop_in_time());
                    read::live_until(config, car, &args.sensors, samples, stop)
                });
                answer(live, |l| l.readings.iter().all(|r| r.state == "error"))
            })
        }
        "read_zones" => {
            let args: ZoneArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                let config = &for_call(config, &args.module, args.special_session)?;
                let plan = read::plan_zones(config, &args.module, args.zone.as_deref())?;
                let from = args
                    .from
                    .as_deref()
                    .map(|text| parse_zone_id(text).ok_or("from is a zone id, four hex digits"));
                let limit = Limit {
                    from: from.transpose()?,
                    characters: Some(ZONE_CHARACTERS),
                    stop: Some(stop_in_time()),
                };
                let zones = open(config, cancelled)
                    .and_then(|car| read::read_zones(config, car, plan.limited(limit), false));
                answer(zones, |z| z.zones.iter().all(|zone| !zone.ok))
            })
        }
        "create_plan" => {
            let args: PlanArguments = parse(arguments)?;
            Job {
                uses_car: true,
                work: Box::new(move |start, cancelled| {
                    if cancelled() || signals::received() {
                        return Err("the call was cancelled".into());
                    }
                    let (module, zone) = (&args.module, &args.zone);
                    let start = start.clone();
                    let plan =
                        changing::create_plan(start, module, zone, &args.setting, &args.value);
                    answer(plan, |_| false)
                }),
            }
        }
        "show_plan" => {
            let args: ShowArguments = parse(arguments)?;
            local_job(move |start| {
                answer(changing::show_plan(start.clone(), &args.plan), |_| false)
            })
        }
        _ => return Err(ErrorData::invalid_params("unknown tool", None)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_with_a_code_is_not_nothing_although_a_unit_is_missing() {
        let list = |codes: Option<&str>, once: Option<&str>| CodeList {
            ok: false,
            codes: codes.map(|code| vec![code.to_owned()]),
            seen_once: once.map(str::to_owned).into_iter().collect(),
            readings: 2,
            reason: Some("control unit 7E9 did not answer".into()),
        };
        assert!(says_nothing(&list(None, None)));
        assert!(!says_nothing(&list(Some("P0171"), None)));
        assert!(!says_nothing(&list(None, Some("P0171"))));
    }
}
