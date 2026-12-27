//! The head unit check, for BMW and MINI only: whether anything about a head unit stands against
//! CarPlay on it, as far as a report from the unit can tell. A person runs a short text on the unit
//! and brings what it printed. Argamak opens no connection to the unit and changes nothing.

mod forms;
mod report;
mod verdict;

pub use verdict::{Finding, HeadUnit, Information, Outcome, Verdict};

use crate::car::Config;
use crate::knowledge;
use std::path::Path;

/// The text that a person runs on the head unit. It only reads.
const COLLECT: &str = include_str!("collect.sh");

/// The name of the head unit that can be checked in this family of cars.
fn unit_of(config: &Config) -> Result<&str, String> {
    if let Some(unit) = &config.profile.carplay_unit {
        return Ok(unit);
    }
    let families = knowledge::all()?.into_iter();
    let named = families.filter(|family| family.carplay_unit.is_some());
    let named: Vec<String> = named
        .map(|family| format!("--profile {}", family.id))
        .collect();
    Err(format!(
        "the head unit check is for BMW and MINI only: name the car with {}",
        named.join(" or ")
    ))
}

pub fn collect_text(config: &Config) -> Result<&'static str, String> {
    unit_of(config).map(|_| COLLECT)
}

/// Judges the report in `file`. `unit` is the name of the head unit as the person read it.
pub fn check_report(config: &Config, file: &Path, unit: Option<&str>) -> Result<HeadUnit, String> {
    let wanted = unit_of(config)?;
    let report = report::load(file)?;
    Ok(verdict::judge(&config.profile.id, wanted, unit, &report))
}
