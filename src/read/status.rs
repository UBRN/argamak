//! The adapter, the voltage, and whether the car answers.

use super::standard::{ENGINE_SILENT, Obd};
use crate::car::{Config, Memory, Question, start_in};
use crate::common::Source;
use crate::link::Transport;
use serde::Serialize;

#[derive(Serialize)]
pub struct Status {
    pub source: Source,
    pub profile: String,
    pub port: Option<String>,
    pub adapter: String,
    pub voltage: Option<f64>,
    pub voltage_reason: Option<String>,
    pub car_answers: bool,
    pub car_reason: Option<String>,
    pub protocol: Option<String>,
    /// The control units that answered, by identifier.
    pub control_units: Vec<String>,
    pub notes: Vec<String>,
}

pub fn status(config: &Config, transport: Box<dyn Transport>) -> Result<Status, String> {
    status_in(config, transport, &Memory::default(), &mut None)
}

/// The same as the first step of a longer command. `question` is the first question to the car, which may
/// have been begun on another connection.
pub(super) fn status_in(
    config: &Config,
    transport: Box<dyn Transport>,
    memory: &Memory,
    question: &mut Option<Question>,
) -> Result<Status, String> {
    let (mut elm, adapter) = start_in(transport, memory)?;
    let source = elm.source();
    let (voltage, voltage_reason) = match elm.voltage() {
        Ok(volts) => (Some(volts), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let (car_reason, control_units, protocol) = match Obd::connect_within(config, elm, question) {
        Ok(mut obd) => {
            // Another unit may still be on its way.
            let ended = obd.elm.end();
            let units = obd
                .elm
                .heard_from()
                .iter()
                .map(ToString::to_string)
                .collect();
            let silent_engine = obd.engine_is_silent().then(|| ENGINE_SILENT.to_owned());
            let late = ended.or_else(|| obd.elm.lost().map(str::to_owned));
            let problems = silent_engine.into_iter().chain(obd.problems()).chain(late);
            let problems: Vec<String> = problems.collect();
            let reason = (!problems.is_empty()).then(|| problems.join("; "));
            let protocol = "ISO 15765-4 CAN, 11-bit, 500 kbit/s".to_owned();
            (reason, units, Some(protocol))
        }
        Err(reason) => (Some(reason), Vec::new(), None),
    };
    Ok(Status {
        source,
        profile: config.profile.id.clone(),
        port: config
            .target
            .adapter()
            .filter(|_| source == Source::Vehicle),
        adapter,
        voltage,
        voltage_reason,
        car_answers: car_reason.is_none(),
        car_reason,
        protocol,
        control_units,
        notes: config.notes(source),
    })
}
