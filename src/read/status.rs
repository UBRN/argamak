//! The adapter, the voltage, and whether the car answers.

use super::standard::{ENGINE_SILENT, Obd};
use crate::car::{Config, start};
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
    let (mut elm, adapter) = start(transport)?;
    let source = elm.source();
    let (voltage, voltage_reason) = match elm.voltage() {
        Ok(volts) => (Some(volts), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let (car_reason, control_units, protocol) = match Obd::connect(config, elm) {
        Ok(obd) => {
            let units = obd.units.keys().map(ToString::to_string).collect();
            let silent_engine = obd.engine_is_silent().then(|| ENGINE_SILENT.to_owned());
            let problems: Vec<String> = silent_engine
                .into_iter()
                .chain(obd.units.into_values().flatten())
                .collect();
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
