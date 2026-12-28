//! A short text about one car: what answered and what did not. It is made to be posted, so it holds
//! no value read from the car, no fault code and no path, and nothing that says whose car it is.

use super::faults::{CodeList, Faults, Lists, SEEN_ONCE};
use super::identify::read_identifiers;
use super::live::{Sampled, sample};
use super::module_faults::{ModuleReadings, each_once};
use super::status::status_in;
use super::{Identified, Status, plan_faults, plan_identify};
use crate::car::{Config, Heard, Memory};
use crate::common::Source;
use crate::knowledge::definitions::data_looks_like_identity;
use crate::knowledge::{Module, VARIANT_IDENTIFIER};
use crate::link::{Reused, Transport};
use serde::Serialize;
use std::collections::BTreeSet;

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

/// Whether somebody typed the last seven characters of a vehicle number, which BMW writes on their
/// own: five digits behind two letters or digits, such as A123456. No model name looks like that.
fn holds_short_vehicle_number(text: &str) -> bool {
    let mut parts = text.split(|c: char| !c.is_ascii_alphanumeric());
    parts.any(|part| part.len() == 7 && part.bytes().skip(2).all(|b| b.is_ascii_digit()))
}

impl About {
    fn check(&self, profile: &str) -> Result<(), String> {
        let mut texts = [&self.car, &self.adapter].into_iter().flatten();
        let numbered =
            |text: &String| data_looks_like_identity(text.as_bytes()) || holds_vehicle_number(text);
        let is_bmw = profile.starts_with("bmw-") || profile.starts_with("mini-");
        let short = is_bmw && self.car.as_deref().is_some_and(holds_short_vehicle_number);
        match short || texts.any(numbered) {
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
    about.check(&config.profile.id)?;
    let modules = each_once(config, modules)?;
    let link = Reused::default();
    let memory = Memory::default();
    let state = status_in(config, link.next(&mut *open)?, &memory, &mut None);
    // The same connection is used to the end, unless a step leaves it uncertain. The reason names the
    // port or the adapter, and that can be a person's name.
    let mut next = || {
        link.next(&mut *open).map_err(|_| {
            "the step before this one lost the connection, and the adapter could not be opened again"
                .to_owned()
        })
    };
    let open: Open = &mut next;
    let there = state.is_ok();
    let first = First::new(config, state);
    let mut lists = Lists::new(config, &memory);
    lists.leave_out("not asked for, because the first question to the car failed".into());
    let live = first.answers.then(|| {
        lists.read(open);
        open().and_then(|link| sample(config, link, &[], 1, None, &memory))
    });
    let modules = modules.into_iter().filter(|_| there);
    let modules = modules.map(|module| Named::ask(config, open, module, &memory));
    let modules: Vec<Named> = modules.collect();
    // Judged after everything, because a code can come late, also while something else is read.
    let mut checks = first.checks;
    let heard = memory.heard();
    match lists.judged(&heard) {
        Ok(found) => checks.extend(fault_lists(found)),
        Err(reason) if first.answers => checks.push(check("fault codes", Err(reason))),
        Err(_) => {}
    }
    checks.extend(live.into_iter().flat_map(|live| live_values(live, &heard)));
    checks.extend(modules.into_iter().flat_map(|one| one.checks(&heard)));
    Ok(TestReport {
        source: first.source,
        version: env!("CARGO_PKG_VERSION"),
        computer: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        about,
        connection: config.target.kind(),
        profile: config.profile.id.clone(),
        checks,
    })
}

/// How the first question went.
struct First {
    source: Source,
    checks: Vec<Check>,
    /// Whether any control unit answered it.
    answers: bool,
}

impl First {
    fn new(config: &Config, state: Result<Status, String>) -> First {
        let state = match state {
            Ok(state) => state,
            Err(reason) => {
                return First {
                    source: config.target.source(),
                    checks: vec![check("adapter", Err(reason))],
                    answers: false,
                };
            }
        };
        let volts = state.voltage.map(|volts| format!("{volts} V"));
        let units = state.control_units.join(", ");
        let obd = match state.car_reason {
            None => Ok(format!("control units {units}")),
            Some(reason) => Err(reason),
        };
        First {
            source: state.source,
            answers: obd.is_ok() || !units.is_empty(),
            checks: vec![
                check("adapter", Ok(state.adapter)),
                check(
                    "supply voltage",
                    volts.ok_or(or_unknown(state.voltage_reason)),
                ),
                check("standard OBD-II", obd),
            ],
        }
    }
}

/// A module that a person named, asked for what its profile offers.
struct Named<'a> {
    module: &'a Module,
    kind: Option<Result<Identified, String>>,
    codes: Option<ModuleReadings<'a>>,
}

impl<'a> Named<'a> {
    fn ask(config: &'a Config, open: Open, module: &'a Module, memory: &Memory) -> Named<'a> {
        let kind = plan_identify(config, &module.name).is_ok().then(|| {
            let link = open()?;
            read_identifiers(config, link, module, &module.identify, false, memory)
        });
        let codes = plan_faults(config, &module.name).is_ok();
        let codes = codes.then(|| ModuleReadings::read(config, open(), module, memory));
        Named {
            module,
            kind,
            codes,
        }
    }

    fn checks(self, heard: &Heard) -> Vec<Check> {
        let name = &self.module.name;
        let kind = self.kind.map(|kind| {
            let mut found = kind?;
            found.take_back(&heard.strays, self.module);
            with_session(kind_shown(&found, name), found.session, found.cleanup)
        });
        let kind = kind.map(|kind| check(&format!("module {name}"), kind));
        let codes = self.codes.map(|codes| gives_codes(&codes, heard));
        let codes = codes.map(|codes| check(&format!("module {name} fault codes"), codes));
        kind.into_iter().chain(codes).collect()
    }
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
fn fault_lists(found: Faults) -> Vec<Check> {
    let refused = found
        .notes
        .iter()
        .filter(|note| note.contains("does not know the setting"));
    let refused: Vec<Check> = refused
        .map(|note| check("adapter setting", Err(note.clone())))
        .collect();
    let judged = |list: CodeList| match list.ok {
        true => Ok(match list.codes.map_or(0, |codes| codes.len()) {
            0 => "a complete list, no codes".to_owned(),
            1 => "a complete list with 1 code".to_owned(),
            count => format!("a complete list with {count} codes"),
        }),
        false => Err(with_seen(list.reason, list.seen_once.len())),
    };
    let lists = [
        check("stored fault codes", judged(found.stored)),
        check("pending fault codes", judged(found.pending)),
        check("permanent fault codes", judged(found.permanent)),
    ];
    lists.into_iter().chain(refused).collect()
}

/// Why a list is not known, with how many codes came, but not in two readings. The codes are the person's.
fn with_seen(reason: Option<String>, seen_once: usize) -> String {
    let reason = or_unknown(reason);
    match seen_once {
        0 => reason,
        1 => format!("{reason}; 1 code was {SEEN_ONCE}"),
        more => format!("{reason}; {more} codes were {SEEN_ONCE}"),
    }
}

/// Which live values the car gives. Those it says it does not have are left out.
fn live_values(sampled: Result<Sampled, String>, heard: &Heard) -> Vec<Check> {
    let sampled = match sampled {
        Ok(sampled) => sampled,
        Err(reason) => return vec![check("live values", Err(reason))],
    };
    let ended = sampled.ended.clone();
    let ended = ended.map(|reason| check("live values", Err(reason)));
    let found = sampled.judged(heard);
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
        .chain(ended)
        .collect()
}

/// Whether a module gives its fault codes.
fn gives_codes(codes: &ModuleReadings, heard: &Heard) -> Result<String, String> {
    let found = codes.judged(heard)?;
    // One fault may have come in two states.
    let seen_once: BTreeSet<&String> = found.seen_once.iter().map(|one| &one.code).collect();
    let seen_once = seen_once.len();
    let gave = match found.ok {
        true => Ok("a complete list".into()),
        false => Err(with_seen(found.reason, seen_once)),
    };
    with_session(gave, found.session, found.cleanup)
}

/// Adds which session was used, and how the module was left when that is not certain.
fn with_session(
    gave: Result<String, String>,
    session: &str,
    cleanup: Option<String>,
) -> Result<String, String> {
    let add = |text: String| match &cleanup {
        Some(cleanup) => format!("{text}; {session} session; {cleanup}"),
        None => format!("{text}; {session} session"),
    };
    gave.map(add).map_err(add)
}

/// What a module says it is.
fn kind_shown(found: &Identified, name: &str) -> Result<String, String> {
    if let Some(variant) = &found.variant {
        return Ok(format!("identified as {variant}"));
    }
    let id = format!("{VARIANT_IDENTIFIER:04X}");
    let answered = found.identifiers.iter().filter(|one| one.ok).count();
    match &found.variant_reason {
        // The full reason holds the bytes, and nobody knows what an unknown unit puts there.
        Some(_) if found.identifiers.iter().any(|one| one.id == id && one.ok) => Err(format!(
            "not identified: {id} was read, but it matches no known kind. `argamak identify {name}` \
             shows its bytes"
        )),
        Some(reason) => Err(format!("not identified: {reason}")),
        None if answered == 0 => Err(format!("gave none of its identification{}", missing(found))),
        None => Ok(format!(
            "gave {answered} of {} identification values{}",
            found.identifiers.len(),
            missing(found)
        )),
    }
}

/// What a module did not give of its identification, and why. A reason holds no bytes.
fn missing(found: &Identified) -> String {
    let failed = found.identifiers.iter().filter(|one| !one.ok);
    let failed = failed.map(|one| {
        let why = one.reason.as_deref().unwrap_or("no reason is known");
        format!("; {}: {why}", one.id)
    });
    failed.collect()
}
