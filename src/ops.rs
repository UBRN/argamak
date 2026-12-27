//! The operations every client uses. Each result says where it came from.

use crate::ble;
use crate::elm::{Answers, Elm, ElmError};
use crate::guard::Request;
use crate::module::GIVE_UP_AFTER;
use crate::obd::{self, SENSORS, Sensor};
use crate::profile::{self, Profile};
use crate::sim::Simulator;
use crate::transport::{CanId, Serial, Transport};
use crate::zones::clean;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub use crate::module::{
    Definitions, Identified, Identifier, Limit, ModuleFaults, Stop, ZonePlan, ZoneReading, Zones,
    identify, is_identity, load_definitions, module_faults, plan_faults, plan_identify, plan_zones,
    read_zones, zone_file,
};
pub use crate::transport::Source;

/// What a client is connected to, fixed when it starts.
pub struct Config {
    /// A serial port. Without one and without `ble` the target is the
    /// simulator.
    pub port: Option<String>,
    /// The name of a Bluetooth LE adapter.
    pub ble: Option<String>,
    pub profile: Profile,
    pub zones_dir: Option<PathBuf>,
    /// The kind of a module that comes in several, named by the person.
    pub definitions: Option<String>,
}

impl Config {
    /// The configured target. A result from a car takes its source from the
    /// transport instead.
    pub fn source(&self) -> Source {
        match self.target() {
            Some(_) => Source::Vehicle,
            None => Source::Simulator,
        }
    }

    /// The adapter that was named: a port, or "ble:" and a name.
    fn target(&self) -> Option<String> {
        let ble = self.ble.as_ref().map(|name| format!("ble:{name}"));
        self.port.clone().or(ble)
    }

    /// Opens the simulator, or the adapter that was named.
    pub fn open(&self) -> Result<Box<dyn Transport>, String> {
        match (&self.port, &self.ble) {
            (Some(_), Some(_)) => Err("name a serial port or a Bluetooth adapter, not both".into()),
            (Some(path), None) => match Serial::open(path) {
                Ok(serial) => Ok(Box::new(serial)),
                Err(e) => Err(format!("cannot open {path}: {e}")),
            },
            (None, Some(name)) => Ok(Box::new(ble::open(name)?)),
            (None, None) => Ok(Box::new(Simulator::new())),
        }
    }

    pub(crate) fn notes(&self, source: Source) -> Vec<String> {
        match &self.profile.serial_note {
            Some(note) if source == Source::Vehicle => vec![note.clone()],
            _ => Vec::new(),
        }
    }

    /// An error with the likely reasons, when a real car stayed silent.
    pub(crate) fn explain(&self, source: Source, error: &ElmError) -> String {
        if !silent_car(source, error) {
            return error.to_string();
        }
        let mut text = format!("{error}. Possible causes: ignition off, adapter not seated");
        if let Some(note) = &self.profile.serial_note {
            text.push_str(". The wiring may also be the cause (not certain): ");
            text.push_str(note);
        }
        text
    }
}

/// Whether a real car gave nothing at all to work with.
fn silent_car(source: Source, error: &ElmError) -> bool {
    let silent = matches!(
        error,
        ElmError::NoData | ElmError::UnableToConnect | ElmError::CanError | ElmError::Timeout
    );
    silent && source == Source::Vehicle
}

pub(crate) fn start(transport: Box<dyn Transport>) -> Result<(Elm, String), String> {
    Elm::start(transport).map_err(|e| {
        format!("the adapter did not answer as expected: {e}. Check power, pairing and port")
    })
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// A control unit by the identifier it answers with, such as "7E8".
fn unit(id: CanId) -> String {
    id.to_string()
}

pub fn hex(bytes: &[u8]) -> String {
    let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    pairs.join(" ")
}

// ---- profiles and ports -------------------------------------------------------

#[derive(Serialize)]
pub struct Profiles {
    pub source: Source,
    pub profiles: Vec<Profile>,
}

pub fn profiles(config: &Config) -> Profiles {
    Profiles {
        source: config.source(),
        profiles: profile::all(),
    }
}

#[derive(Serialize)]
pub struct Port {
    pub path: String,
    pub kind: String,
}

#[derive(Serialize)]
pub struct Ports {
    pub source: Source,
    pub ports: Vec<Port>,
    /// The Bluetooth adapters in range, only when a scan was asked for.
    pub bluetooth_le: Option<Vec<String>>,
}

/// Lists serial ports, and with `scan` the Bluetooth adapters in range. Nothing
/// is opened or connected.
pub fn ports(config: &Config, scan: bool) -> Result<Ports, String> {
    use serialport::SerialPortType;
    let found =
        serialport::available_ports().map_err(|e| format!("cannot list serial ports: {e}"))?;
    let ports = found
        .into_iter()
        .map(|port| Port {
            path: clean(&port.port_name),
            kind: match port.port_type {
                SerialPortType::UsbPort(usb) => {
                    clean(format!("usb {}", usb.product.unwrap_or_default()).trim_end())
                }
                SerialPortType::BluetoothPort => "bluetooth".into(),
                SerialPortType::PciPort => "pci".into(),
                SerialPortType::Unknown => "unknown".into(),
            },
        })
        .collect();
    Ok(Ports {
        source: config.source(),
        ports,
        bluetooth_le: scan.then(ble::scan).transpose()?,
    })
}

// ---- standard OBD --------------------------------------------------------------

/// The engine control unit's identifier.
const ENGINE: CanId = CanId::standard(0x7E8);

const ENGINE_SILENT: &str = "the engine unit 7E8 did not answer, so this is not the whole car";

/// Support bitmaps of one range, by control unit.
type Bitmaps = BTreeMap<CanId, [u8; 4]>;

/// A connection on which the car has answered the standard first request.
struct Obd {
    elm: Elm,
    /// Every unit that answered it, and what was wrong with its answer. These
    /// are the units a fault code list must hear from.
    units: BTreeMap<CanId, Option<String>>,
    /// Support bitmaps by their base parameter.
    bitmaps: BTreeMap<u8, Result<Bitmaps, String>>,
}

fn bitmap(answer: Result<Vec<u8>, ElmError>) -> Result<[u8; 4], ElmError> {
    let answer = answer?;
    let bits = answer.get(2..).unwrap_or_default();
    bits.try_into().map_err(|_| ElmError::Truncated)
}

impl Obd {
    fn connect(config: &Config, mut elm: Elm) -> Result<Obd, String> {
        let source = elm.source();
        let answers = elm.request(&Request::current_data(0x00)).map_err(|e| {
            let why = match &config.profile.obd_note {
                Some(note) if silent_car(source, &e) => format!("{e}. {note}"),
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
                Err(e) => Some(format!("control unit {}: {e}", unit(id))),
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
    fn engine_is_silent(&self) -> bool {
        !self.elm.heard_from().contains(&ENGINE)
    }

    /// The units that offer a parameter.
    fn supporting(&mut self, pid: u8) -> Result<BTreeSet<CanId>, String> {
        let unknown = |why: String| format!("cannot tell whether it is supported: {why}");
        let mut base = 0u8;
        let mut maps = self.bitmaps(base).map_err(unknown)?;
        loop {
            let with = |wanted: u8| -> BTreeSet<CanId> {
                maps.iter()
                    .filter(|(_, bits)| obd::bitmap_has(base, **bits, wanted))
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
                    unit(*id)
                )));
            }
        }
    }
}

// ---- status --------------------------------------------------------------------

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
            let units = obd.units.keys().copied().map(unit).collect();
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
        port: config.target().filter(|_| source == Source::Vehicle),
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

// ---- fault codes ----------------------------------------------------------------

#[derive(Serialize)]
pub struct CodeList {
    /// Whether every control unit gave a complete list.
    pub ok: bool,
    /// An empty list means that no unit has a code. `null` when nothing is
    /// known; when `ok` is false, a list here is incomplete.
    pub codes: Option<Vec<String>>,
    /// Which units are missing from the list and why.
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Faults {
    pub source: Source,
    pub profile: String,
    pub stored: CodeList,
    pub pending: CodeList,
    pub permanent: CodeList,
    pub notes: Vec<String>,
}

/// Judges one list against every unit heard anywhere in the operation.
fn code_list(
    config: &Config,
    source: Source,
    units: &BTreeSet<CanId>,
    reply: Result<Answers, ElmError>,
) -> CodeList {
    let mut answers = match reply {
        Ok(answers) => answers,
        Err(e) => {
            return CodeList {
                ok: false,
                codes: None,
                reason: Some(config.explain(source, &e)),
            };
        }
    };
    let mut codes: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for &id in units {
        let found = answers
            .remove(&id)
            .map(|answer| answer.and_then(|message| obd::decode_codes(&message)));
        match found {
            Some(Ok(found)) => {
                for code in found {
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
            Some(Err(e)) => problems.push(format!("control unit {}: {e}", unit(id))),
            None => problems.push(format!("control unit {} did not answer", unit(id))),
        }
    }
    let ok = problems.is_empty();
    CodeList {
        ok,
        codes: (ok || !codes.is_empty()).then_some(codes),
        reason: (!ok).then(|| problems.join("; ")),
    }
}

pub fn faults(config: &Config, transport: Box<dyn Transport>) -> Result<Faults, String> {
    let (elm, _) = start(transport)?;
    let source = elm.source();
    let mut obd = Obd::connect(config, elm)?;
    // All three are read first: a unit may be heard for the first time in the last.
    let [stored, pending, permanent] = [
        Request::stored_codes(),
        Request::pending_codes(),
        Request::permanent_codes(),
    ]
    .map(|request| obd.elm.request(&request));
    let mut units = obd.elm.heard_from().clone();
    units.extend(obd.units.keys());
    // No list is complete without the engine unit.
    units.insert(ENGINE);
    let mut notes = config.notes(source);
    if obd.engine_is_silent() {
        notes.push(ENGINE_SILENT.into());
    }
    let list = |reply| code_list(config, source, &units, reply);
    Ok(Faults {
        source,
        profile: config.profile.id.clone(),
        stored: list(stored),
        pending: list(pending),
        permanent: list(permanent),
        notes,
    })
}

// ---- live values -----------------------------------------------------------------

pub const MAX_SAMPLES: u32 = 100;

#[derive(Serialize)]
pub struct Reading {
    pub name: &'static str,
    pub unit: &'static str,
    /// "ok", "unsupported" or "error".
    pub state: &'static str,
    /// The control unit the numbers come from.
    pub control_unit: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub count: u32,
    pub failed: u32,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Live {
    pub source: Source,
    pub profile: String,
    pub samples: u32,
    pub readings: Vec<Reading>,
    pub notes: Vec<String>,
}

pub fn sensor_names() -> Vec<&'static str> {
    SENSORS.iter().map(|s| s.name).collect()
}

/// Checks what a client asked for, before anything is opened. An empty list of
/// names means all sensors.
pub fn plan_live(names: &[String], samples: u32) -> Result<Vec<&'static Sensor>, String> {
    if !(1..=MAX_SAMPLES).contains(&samples) {
        return Err(format!("samples must be between 1 and {MAX_SAMPLES}"));
    }
    if names.is_empty() {
        return Ok(SENSORS.iter().collect());
    }
    let mut found: Vec<&'static Sensor> = Vec::new();
    for name in names {
        let sensor = obd::sensor(name)
            .ok_or_else(|| format!("unknown sensor; choose from: {}", sensor_names().join(", ")))?;
        if !found.iter().any(|s| s.pid == sensor.pid) {
            found.push(sensor);
        }
    }
    Ok(found)
}

/// One sensor while it is being sampled.
struct Sampling {
    sensor: &'static Sensor,
    state: &'static str,
    /// The units that listed this value: only their answers are used.
    units: BTreeSet<CanId>,
    /// Units that answered without having listed it.
    unlisted: BTreeSet<CanId>,
    /// Per unit: the wider range its values must be read with, 0 for none.
    ranges: BTreeMap<CanId, Result<u8, String>>,
    values: BTreeMap<CanId, Vec<f64>>,
    errors: BTreeMap<CanId, String>,
    reason: Option<String>,
    /// Why sampling ended before the last reading.
    ended: Option<String>,
}

impl Sampling {
    fn prepare(obd: &mut Obd, sensor: &'static Sensor) -> Sampling {
        let mut sampling = Sampling {
            sensor,
            state: "ok",
            units: BTreeSet::new(),
            unlisted: BTreeSet::new(),
            ranges: BTreeMap::new(),
            values: BTreeMap::new(),
            errors: BTreeMap::new(),
            reason: None,
            ended: None,
        };
        match obd.supporting(sensor.pid) {
            Ok(units) if units.is_empty() => {
                sampling.state = "unsupported";
                sampling.reason = Some("the car does not offer this value".into());
            }
            Ok(units) => {
                sampling.units = units;
                sampling.read_ranges(obd);
            }
            Err(reason) => {
                sampling.state = "error";
                sampling.reason = Some(reason);
            }
        }
        sampling
    }

    fn read_ranges(&mut self, obd: &mut Obd) {
        let Some((pid, length, byte)) = self.sensor.range_parameter() else {
            return;
        };
        let units = match obd.supporting(pid) {
            Ok(units) => units,
            Err(reason) => {
                self.state = "error";
                self.reason = Some(format!("its scaling is unknown: {reason}"));
                return;
            }
        };
        if units.is_empty() {
            return;
        }
        let answers = obd.elm.request(&Request::current_data(pid));
        for id in units {
            let range = match answers.as_ref().map(|a| a.get(&id)) {
                Ok(Some(Ok(message))) if message.len() == 2 + length => Ok(message[2 + byte]),
                _ => Err("its scaling could not be read".to_owned()),
            };
            self.ranges.insert(id, range);
        }
    }

    /// One reading. `None` when nothing was asked, otherwise whether the car
    /// answered at all.
    fn sample(&mut self, config: &Config, obd: &mut Obd) -> Option<bool> {
        if self.state != "ok" {
            return None;
        }
        let answers = match obd.elm.request(&Request::current_data(self.sensor.pid)) {
            Ok(answers) => answers,
            Err(e) => {
                self.reason = Some(config.explain(obd.elm.source(), &e));
                return Some(e != ElmError::NoData);
            }
        };
        for (id, answer) in answers {
            if !self.units.contains(&id) {
                self.unlisted.insert(id);
                continue;
            }
            let value = self
                .ranges
                .get(&id)
                .cloned()
                .unwrap_or(Ok(0))
                .and_then(|range| {
                    answer
                        .and_then(|m| self.sensor.decode(m.get(2..).unwrap_or_default(), range))
                        .map_err(|e| e.to_string())
                });
            match value {
                Ok(value) => self.values.entry(id).or_default().push(value),
                Err(e) => {
                    self.errors.insert(id, e);
                }
            }
        }
        Some(true)
    }

    /// The numbers of one unit only: the engine unit's if it gave any.
    fn finish(mut self, samples: u32, notes: &mut Vec<String>) -> Reading {
        let chosen = match self.values.contains_key(&ENGINE) {
            true => Some(ENGINE),
            false => self.values.keys().next().copied(),
        };
        if let Some(id) = chosen
            && self.values.len() > 1
        {
            notes.push(format!(
                "{}: {} control units answered; the values are those of {}",
                self.sensor.name,
                self.values.len(),
                unit(id)
            ));
        }
        for id in &self.unlisted {
            notes.push(format!(
                "{}: control unit {} answered without listing this value; not used",
                self.sensor.name,
                unit(*id)
            ));
        }
        if chosen != Some(ENGINE) && self.units.contains(&ENGINE) {
            let why = self.errors.get(&ENGINE).map_or("no answer", String::as_str);
            notes.push(format!(
                "{}: the engine unit 7E8 gave no value: {why}",
                self.sensor.name
            ));
        }
        let values = chosen
            .and_then(|id| self.values.remove(&id))
            .unwrap_or_default();
        let count = values.len() as u32;
        if self.state == "ok" && count == 0 {
            self.state = "error";
        }
        let failed = match self.state {
            "ok" => samples - count,
            "error" => samples,
            _ => 0,
        };
        if failed > 0 {
            let of_unit = self.errors.remove(&chosen.unwrap_or(ENGINE));
            let reason = self
                .ended
                .take()
                .or(of_unit)
                .or(self.reason)
                .or_else(|| self.errors.pop_first().map(|(_, error)| error));
            self.reason = reason.or_else(|| Some("the control unit did not answer".into()));
        }
        Reading {
            name: self.sensor.name,
            unit: self.sensor.unit,
            state: self.state,
            control_unit: chosen.map(unit),
            min: values.iter().copied().reduce(f64::min).map(round),
            max: values.iter().copied().reduce(f64::max).map(round),
            mean: (count > 0).then(|| round(values.iter().sum::<f64>() / f64::from(count))),
            count,
            failed,
            reason: self.reason.filter(|_| failed > 0 || self.state != "ok"),
        }
    }
}

/// Reads until every sample is taken, the car stops answering, or `stop` gives
/// a reason. Returns that reason, if it ended early.
fn take_samples(
    config: &Config,
    obd: &mut Obd,
    sampling: &mut [Sampling],
    samples: u32,
    stop: Option<&Stop>,
) -> Option<String> {
    let mut silent = 0;
    for _ in 0..samples {
        for one in sampling.iter_mut() {
            if let Some(reason) = stop.and_then(|stop| stop()) {
                return Some(reason.into());
            }
            match one.sample(config, obd) {
                Some(true) => silent = 0,
                Some(false) => silent += 1,
                None => {}
            }
            if silent >= GIVE_UP_AFTER {
                return Some(format!(
                    "the car stopped answering: {GIVE_UP_AFTER} requests in a row got no answer"
                ));
            }
        }
    }
    None
}

pub fn live(
    config: &Config,
    transport: Box<dyn Transport>,
    names: &[String],
    samples: u32,
) -> Result<Live, String> {
    live_until(config, transport, names, samples, None)
}

/// [`live`] that `stop` can end early.
pub fn live_until(
    config: &Config,
    transport: Box<dyn Transport>,
    names: &[String],
    samples: u32,
    stop: Option<Stop>,
) -> Result<Live, String> {
    let sensors = plan_live(names, samples)?;
    let (elm, _) = start(transport)?;
    let source = elm.source();
    let mut obd = Obd::connect(config, elm)?;
    let mut sampling: Vec<Sampling> = sensors
        .into_iter()
        .map(|sensor| Sampling::prepare(&mut obd, sensor))
        .collect();
    let ended = take_samples(config, &mut obd, &mut sampling, samples, stop.as_ref());
    let mut notes = config.notes(source);
    if obd.engine_is_silent() {
        notes.push(ENGINE_SILENT.into());
    }
    if let Some(reason) = ended {
        notes.push(format!("sampling ended early: {reason}"));
        for one in &mut sampling {
            one.ended = Some(reason.clone());
        }
    }
    let readings = sampling
        .into_iter()
        .map(|one| one.finish(samples, &mut notes))
        .collect();
    Ok(Live {
        source,
        profile: config.profile.id.clone(),
        samples,
        readings,
        notes,
    })
}
