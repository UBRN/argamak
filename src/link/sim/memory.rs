//! What the simulated car remembers between two starts of the program: its changed settings, in one
//! small file. Deleting the file gives a car as it left the factory.

use crate::common::{from_hex, hex, parse_zone_id, read_own};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::{fs, io};

/// Unit name, zone number and bytes, all as text.
type Changed = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Default)]
pub(super) struct Memory {
    file: Option<PathBuf>,
    changed: Changed,
}

impl Memory {
    pub fn load(file: Option<PathBuf>) -> Result<Memory, String> {
        let Some(path) = &file else {
            return Ok(Memory::default());
        };
        let changed = match read_own(path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|_| {
                format!(
                    "the memory of the simulated car, {}, cannot be understood; delete it to start \
                     with a new simulated car",
                    path.display()
                )
            })?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Changed::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Ok(Memory { file, changed })
    }

    pub fn of(&self, unit: &str) -> Vec<(u16, Vec<u8>)> {
        let zones = self.changed.get(unit).into_iter().flatten();
        // Only a file that somebody edited holds anything else, and the car then has its first value.
        zones
            .filter_map(|(zone, data)| Some((parse_zone_id(zone)?, from_hex(data)?)))
            .collect()
    }

    /// Keeps a new value. The file is whole at every moment.
    pub fn keep(&mut self, unit: &str, zone: u16, data: &[u8]) -> io::Result<()> {
        let zones = self.changed.entry(unit.to_owned()).or_default();
        zones.insert(format!("{zone:04X}"), hex(data));
        let Some(path) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("new");
        fs::write(&new, serde_json::to_vec_pretty(&self.changed)?)?;
        fs::rename(&new, path)
    }
}
