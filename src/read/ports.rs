//! What there is to choose from: car families, serial ports and Bluetooth adapters. Nothing is
//! opened or connected.

use crate::car::Config;
use crate::common::Source;
use crate::knowledge::{self, Profile};
use crate::link::{ble, serial};
use serde::Serialize;

#[derive(Serialize)]
pub struct Profiles {
    pub source: Source,
    pub profiles: Vec<Profile>,
}

pub fn profiles(config: &Config) -> Profiles {
    Profiles {
        source: config.target.source(),
        profiles: knowledge::all(),
    }
}

#[derive(Serialize)]
pub struct Port {
    pub path: String,
    pub kind: String,
    /// Why this is not a port to connect to.
    pub note: Option<String>,
}

#[derive(Serialize)]
pub struct Ports {
    pub source: Source,
    pub ports: Vec<Port>,
    /// The Bluetooth adapters in range, only when a scan was asked for.
    pub bluetooth_le: Option<Vec<String>>,
}

/// Lists serial ports, and with `scan` the Bluetooth adapters in range.
pub fn ports(config: &Config, scan: bool) -> Result<Ports, String> {
    let ports = serial::list()?.into_iter().map(|port| Port {
        path: port.path,
        kind: port.kind,
        note: port.note,
    });
    Ok(Ports {
        source: config.target.source(),
        ports: ports.collect(),
        bluetooth_le: scan.then(ble::scan).transpose()?,
    })
}
