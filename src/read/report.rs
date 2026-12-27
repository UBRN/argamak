//! A short text about one car: what answered and what did not. It is made to be posted, so it holds
//! no value read from the car, no fault code and no path, and nothing that says whose car it is.

use super::{
    CodeList, Identified, faults, identify, live, module_faults, plan_faults, plan_identify, status,
};
use crate::car::Config;
use crate::common::Source;
use crate::knowledge::VARIANT_IDENTIFIER;
use crate::knowledge::definitions::data_looks_like_identity;
use crate::link::{Reused, Transport};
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

pub(super) type Open<'a> = &'a mut dyn FnMut() -> Result<Box<dyn Transport>, String>;

/// Whether 17 characters can be a vehicle number (VIN): it has many digits, and ends in digits in most
/// cars.
fn fits_vehicle_number(text: &[u8]) -> bool {
    // People type these letters for the digits they look like.
    let is_digit = |b: &&u8| b.is_ascii_digit() || b"IOQ".contains(&b.to_ascii_uppercase());
    let digits = |part: &[u8]| part.iter().filter(is_digit).count();
    let end = text.last_chunk::<4>();
    text.len() == 17
        && text.iter().all(u8::is_ascii_alphanumeric)
        && digits(text) >= 6
        && end.is_some_and(|end| digits(end) == 4)
}

/// Whether somebody typed a vehicle number, also in lower case or in groups with anything between them.
/// A group begins and ends with the number, so that "Mazda 6 2.2 AWD 2021" is not taken for one; a
/// model year behind such a name does not count as the end of a number.
fn holds_vehicle_number(text: &str) -> bool {
    let parts = text.split(|c: char| !c.is_alphanumeric());
    let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    let is_year =
        |part: &str| part.len() == 4 && (part.starts_with("19") || part.starts_with("20"));
    let glued = |part: &&str| part.as_bytes().windows(17).any(fits_vehicle_number);
    let mut starts = (0..parts.len()).filter_map(|first| parts.get(first..));
    let grouped = starts.any(|rest| {
        let mut joined = String::new();
        for part in rest {
            joined.push_str(part);
            if joined.len() >= 17 {
                return fits_vehicle_number(joined.as_bytes()) && !is_year(part);
            }
        }
        false
    });
    grouped || parts.iter().any(glued)
}

impl About {
    fn check(&self) -> Result<(), String> {
        let mut texts = [&self.car, &self.adapter].into_iter().flatten();
        let numbered =
            |text: &String| data_looks_like_identity(text.as_bytes()) || holds_vehicle_number(text);
        match texts.any(numbered) {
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
    let link = Reused::default();
    let state = status(config, link.next(&mut *open)?);
    // The same connection is used to the end, unless a step leaves it uncertain. The reason names the
    // port or the adapter, and that can be a person's name.
    let mut next = || {
        link.next(&mut *open).map_err(|_| {
            "the step before this one lost the connection, and the adapter could not be opened again"
                .to_owned()
        })
    };
    let open: Open = &mut next;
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
                checks.extend(module(config, open, name));
            }
            state.source
        }
    };
    Ok(TestReport {
        source,
        version: env!("CARGO_PKG_VERSION"),
        computer: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        about,
        connection: config.target.kind(),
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

/// What a module says it is, and whether it gives its fault codes, as far as the profile offers that.
fn module(config: &Config, open: Open, name: &str) -> Vec<Check> {
    let mut checks = Vec::new();
    if plan_identify(config, name).is_ok() {
        let kind = kind_of(config, open, name);
        checks.push(check(&format!("module {name}"), kind));
    }
    if plan_faults(config, name).is_ok() {
        let gave = gives_codes(config, open, name);
        checks.push(check(&format!("module {name} fault codes"), gave));
    }
    checks
}

fn gives_codes(config: &Config, open: Open, name: &str) -> Result<String, String> {
    let found = module_faults(config, open()?, name)?;
    let gave = match found.ok {
        true => Ok("a complete list".into()),
        false => Err(or_unknown(found.reason)),
    };
    with_cleanup(gave, found.cleanup)
}

/// Adds how the module was left, when that is not certain.
fn with_cleanup(gave: Result<String, String>, cleanup: Option<String>) -> Result<String, String> {
    let add = |text: String| match &cleanup {
        Some(cleanup) => format!("{text}; {cleanup}"),
        None => text,
    };
    gave.map(add).map_err(add)
}

fn kind_of(config: &Config, open: Open, name: &str) -> Result<String, String> {
    let mut found = identify(config, open()?, name, false)?;
    let cleanup = found.cleanup.take();
    with_cleanup(kind_shown(found, name), cleanup)
}

fn kind_shown(found: Identified, name: &str) -> Result<String, String> {
    if let Some(variant) = found.variant {
        return Ok(format!("identified as {variant}"));
    }
    let id = format!("{VARIANT_IDENTIFIER:04X}");
    let answered = found.identifiers.iter().filter(|one| one.ok).count();
    match found.variant_reason {
        // The full reason holds the bytes, and nobody knows what an unknown unit puts there.
        Some(_) if found.identifiers.iter().any(|one| one.id == id && one.ok) => Err(format!(
            "not identified: {id} was read, but it matches no known kind. `argamak identify {name}` \
             shows its bytes"
        )),
        Some(reason) => Err(format!("not identified: {reason}")),
        None if answered == 0 => Err("gave none of its identification".into()),
        None => Ok(format!(
            "gave {answered} of {} identification values",
            found.identifiers.len()
        )),
    }
}
