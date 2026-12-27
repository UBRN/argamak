//! A short text about one car: what answered and what did not. It is made to be posted, so it holds
//! no value read from the car, no fault code and no path, and nothing that says whose car it is.

use super::{CodeList, faults, identify, live, module_faults, plan_faults, plan_identify, status};
use crate::car::Config;
use crate::common::Source;
use crate::knowledge::definitions::data_looks_like_identity;
use crate::link::{Target, Transport};
use serde::Serialize;

/// What only the person knows.
#[derive(Clone, Debug, Default, Serialize)]
pub struct About {
    pub car: Option<String>,
    pub year: Option<u16>,
    pub adapter: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub what: String,
    pub answered: bool,
    /// What came, or why nothing did.
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct TestReport {
    pub source: Source,
    pub version: &'static str,
    /// The operating system and the kind of processor.
    pub computer: String,
    pub about: About,
    /// "simulator", "serial port" or "Bluetooth LE".
    pub connection: &'static str,
    pub profile: String,
    pub checks: Vec<Check>,
}

type Open<'a> = &'a mut dyn FnMut() -> Result<Box<dyn Transport>, String>;

impl About {
    fn check(&self) -> Result<(), String> {
        let texts = [&self.car, &self.adapter].into_iter().flatten();
        match texts.map(|text| text.as_bytes()).any(data_looks_like_identity) {
            true => Err(
                "the description seems to hold a vehicle number (VIN) or a serial number; leave it \
                 out, because a report is public"
                    .into(),
            ),
            false => Ok(()),
        }
    }
}

/// Tries what the program can read. Of the modules only those that are named are asked.
pub fn test_report(
    config: &Config,
    about: About,
    modules: &[String],
    open: Open,
) -> Result<TestReport, String> {
    about.check()?;
    for name in modules {
        config.profile.module(name)?;
    }
    let state = status(config, open()?);
    let mut checks = Vec::new();
    let source = match state {
        Err(reason) => {
            checks.push(check("adapter", Err(reason)));
            config.target.source()
        }
        Ok(state) => {
            checks.push(check("adapter", Ok(state.adapter)));
            let volts = state.voltage.map(|volts| format!("{volts} V"));
            checks.push(check(
                "supply voltage",
                volts.ok_or(or_unknown(state.voltage_reason)),
            ));
            let units = state.control_units.join(", ");
            let obd = match state.car_reason {
                None => Ok(format!("control units {units}")),
                Some(reason) => Err(reason),
            };
            let answers = obd.is_ok() || !units.is_empty();
            checks.push(check("standard OBD-II", obd));
            if answers {
                checks.extend(fault_lists(config, open));
                checks.extend(live_values(config, open));
            }
            for name in modules {
                checks.push(check(&format!("module {name}"), module(config, open, name)));
            }
            state.source
        }
    };
    Ok(TestReport {
        source,
        version: env!("CARGO_PKG_VERSION"),
        computer: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        about,
        connection: match config.target {
            Target::Simulator { .. } => "simulator",
            Target::Serial { .. } => "serial port",
            Target::Ble { .. } => "Bluetooth LE",
        },
        profile: config.profile.id.clone(),
        checks,
    })
}

fn or_unknown(reason: Option<String>) -> String {
    reason.unwrap_or_else(|| "no reason is known".into())
}

fn check(what: &str, result: Result<String, String>) -> Check {
    let answered = result.is_ok();
    Check {
        what: what.to_owned(),
        answered,
        detail: result.unwrap_or_else(|reason| reason),
    }
}

/// Whether each list is whole, and how many codes it has. The codes themselves are the person's.
fn fault_lists(config: &Config, open: Open) -> Vec<Check> {
    let found = match open().and_then(|link| faults(config, link)) {
        Ok(found) => found,
        Err(reason) => return vec![check("fault codes", Err(reason))],
    };
    let judged = |list: CodeList| match list.ok {
        true => Ok(match list.codes.map_or(0, |codes| codes.len()) {
            0 => "a complete list, no codes".to_owned(),
            1 => "a complete list with 1 code".to_owned(),
            count => format!("a complete list with {count} codes"),
        }),
        false => Err(or_unknown(list.reason)),
    };
    vec![
        check("stored fault codes", judged(found.stored)),
        check("pending fault codes", judged(found.pending)),
        check("permanent fault codes", judged(found.permanent)),
    ]
}

/// Which live values the car gives. Those it says it does not have are left out.
fn live_values(config: &Config, open: Open) -> Vec<Check> {
    let found = match open().and_then(|link| live(config, link, &[], 1)) {
        Ok(found) => found,
        Err(reason) => return vec![check("live values", Err(reason))],
    };
    let offered = found
        .readings
        .into_iter()
        .filter(|one| one.state != "unsupported");
    offered
        .map(|one| {
            let result = match one.state {
                "ok" => Ok(format!("given by {}", one.control_unit.unwrap_or_default())),
                _ => Err(or_unknown(one.reason)),
            };
            check(&format!("live {}", one.name), result)
        })
        .collect()
}

/// What a module says it is, or whether it gives its fault codes when that is all it is asked for.
fn module(config: &Config, open: Open, name: &str) -> Result<String, String> {
    if plan_identify(config, name).is_err() {
        plan_faults(config, name)?;
        let found = module_faults(config, open()?, name)?;
        return match found.ok {
            true => Ok("gave its fault codes".into()),
            false => Err(or_unknown(found.reason)),
        };
    }
    let found = identify(config, open()?, name, false)?;
    if let Some(variant) = found.variant {
        return Ok(format!("identified as {variant}"));
    }
    if let Some(reason) = found.variant_reason {
        return Err(format!("not identified: {reason}"));
    }
    let answered = found.identifiers.iter().filter(|one| one.ok).count();
    let all = found.identifiers.len();
    match answered {
        0 => Err("gave none of its identification".into()),
        _ => Ok(format!("gave {answered} of {all} identification values")),
    }
}
