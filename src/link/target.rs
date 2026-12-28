//! What a program is connected to, chosen by the person who starts it. A new kind of link is a new
//! file and one more case here.

use super::sim::Simulator;
use super::{ChangeTransport, Transport};
#[cfg(not(target_family = "wasm"))]
use super::{ble, serial::Serial};
use crate::common::Source;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum Target {
    Simulator {
        /// Where the simulated car keeps changed settings. Without it they last as long as the
        /// connection.
        memory: Option<PathBuf>,
    },
    Serial {
        path: String,
        /// Bits per second; the usual one when the person named none.
        speed: Option<u32>,
    },
    /// The name of a Bluetooth LE adapter.
    Ble { name: String },
}

impl Target {
    /// What results will say. A result itself takes its source from the open link.
    pub fn source(&self) -> Source {
        match self {
            Target::Simulator { .. } => Source::Simulator,
            _ => Source::Vehicle,
        }
    }

    /// The kind of link, for a report. It never names the port or the adapter.
    pub fn kind(&self) -> &'static str {
        match self {
            Target::Simulator { .. } => "simulator",
            Target::Serial { .. } => "serial port",
            Target::Ble { .. } => "Bluetooth LE",
        }
    }

    /// The adapter that was named: a port, or "ble:" and a name.
    pub fn adapter(&self) -> Option<String> {
        match self {
            Target::Simulator { .. } => None,
            Target::Serial { path, .. } => Some(path.clone()),
            Target::Ble { name } => Some(format!("ble:{name}")),
        }
    }

    /// A text without the name of the port or the adapter, which can be a person's.
    pub fn without_name(&self, text: &str) -> String {
        match self {
            Target::Serial { path: name, .. } | Target::Ble { name } if !name.is_empty() => {
                text.replace(name.as_str(), "the adapter")
            }
            _ => text.to_owned(),
        }
    }

    pub fn open(&self) -> Result<Box<dyn Transport>, String> {
        self.open_again(&mut None)
    }

    /// The same for one of several connections of a command. `first` keeps which adapter it began with:
    /// another one of the same name may be in another car, and is refused.
    pub fn open_again(&self, first: &mut Option<String>) -> Result<Box<dyn Transport>, String> {
        #[cfg(target_family = "wasm")]
        let _ = first; // The page holds the one connection there is.
        match self {
            Target::Simulator { memory } => Ok(Box::new(Simulator::with_memory(memory.clone())?)),
            #[cfg(not(target_family = "wasm"))]
            Target::Serial { path, speed } => match Serial::open(path, *speed) {
                Ok(serial) => Ok(Box::new(serial)),
                Err(e) => Err(format!(
                    "cannot open {path}: {e}. Is the adapter plugged in, and is no other program \
                     using it?"
                )),
            },
            #[cfg(not(target_family = "wasm"))]
            Target::Ble { name } => Ok(Box::new(ble::open(name, first)?)),
            #[cfg(target_family = "wasm")]
            Target::Serial { .. } => Err("a web page has no serial port".into()),
            #[cfg(target_family = "wasm")]
            Target::Ble { name } => Ok(Box::new(super::web::Web::open(name)?)),
        }
    }

    /// Whether settings can be changed there, or why not. Nothing is opened.
    pub fn takes_changes(&self) -> Result<(), String> {
        self.changeable().map(drop)
    }

    /// Opens a link that takes changes. The simulated car is parked with its engine off, as a
    /// person would leave a car for this.
    pub fn open_for_change(&self) -> Result<Box<dyn ChangeTransport>, String> {
        let car = Simulator::with_memory(self.changeable()?.clone())?;
        Ok(Box::new(car.parked()))
    }

    /// The memory of the simulated car. For a real one there is only an explanation.
    fn changeable(&self) -> Result<&Option<PathBuf>, String> {
        match self {
            Target::Simulator { memory } => Ok(memory),
            _ => Err(format!(
                "settings can be changed in the simulator only, not through {}. This version of \
                 argamak has no way to change a real car, and no option opens one. Nothing was \
                 opened or sent. Leave out --port and --ble to try it on the simulator",
                self.adapter().unwrap_or_default()
            )),
        }
    }
}
