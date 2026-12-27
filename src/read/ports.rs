//! What there is to choose from: car families, serial ports and Bluetooth adapters. Nothing is
//! opened or connected.

use crate::car::Config;
use crate::common::Source;
use crate::knowledge::{self, Profile};
use crate::link::{ble, serial};
use serde::Serialize;

/// One car family in short.
#[derive(Serialize)]
pub struct Family {
    pub id: String,
    pub name: String,
    pub status: String,
    pub notes: String,
    /// The names of its modules.
    pub modules: Vec<String>,
}

/// Every family in short, and in full only the one the program was started with: nothing can be
/// asked of the others, and clients cut a long result.
#[derive(Serialize)]
pub struct Profiles {
    pub source: Source,
    pub profiles: Vec<Family>,
    pub chosen: Profile,
}

pub fn profiles(config: &Config) -> Result<Profiles, String> {
    let short = |family: Profile| Family {
        id: family.id,
        name: family.name,
        status: family.status,
        notes: family.notes,
        modules: family.modules.into_iter().map(|m| m.name).collect(),
    };
    Ok(Profiles {
        source: config.target.source(),
        profiles: knowledge::all()?.into_iter().map(short).collect(),
        chosen: config.profile.clone(),
    })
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
    /// How many other Bluetooth devices were seen, whose names are not told.
    pub other_bluetooth_devices: Option<usize>,
}

/// Lists serial ports, and with `scan` the Bluetooth adapters in range.
pub fn ports(config: &Config, scan: bool) -> Result<Ports, String> {
    let ports = serial::list()?.into_iter().map(|port| Port {
        path: port.path,
        kind: port.kind,
        note: port.note,
    });
    let ports = ports.collect();
    let found = scan.then(ble::scan).transpose()?;
    Ok(Ports {
        source: config.target.source(),
        ports,
        other_bluetooth_devices: found.as_ref().map(|found| found.others),
        bluetooth_le: found.map(|found| found.adapters),
    })
}
