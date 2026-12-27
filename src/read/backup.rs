//! Saving the raw zones of one module to a new file.

use super::choice::{Definitions, plan_zones};
use super::zones::is_identity;
use crate::car::{Config, Raw};
use crate::common::{Source, hex, now, utc};
use crate::knowledge::definitions::{data_looks_like_identity, is_identification};
use crate::link::Transport;
use crate::store::backup::{Backup, FORMAT, Identification, Omitted, Saved};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Written {
    pub source: Source,
    pub profile: String,
    pub module: String,
    pub file: PathBuf,
    /// The definitions that listed the zones, and who chose them.
    pub definitions: Definitions,
    pub saved: usize,
    pub failed: usize,
    /// Every zone was read and the module was left as it was found.
    pub complete: bool,
    pub omitted: Vec<Omitted>,
    pub notes: Vec<String>,
}

const HIDDEN: &str = "identity data is not saved";

pub fn save_backup(
    config: &Config,
    transport: Box<dyn Transport>,
    module_name: &str,
    dir: &Path,
) -> Result<Written, String> {
    let plan = plan_zones(config, module_name, None)?;
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let mut opened = plan.open(config, transport)?;
    let (module, file) = (opened.module, &opened.file);
    let definitions = opened.definitions;

    let mut identification = Vec::new();
    let mut identified = opened.identified.take();
    for &did in &module.identify {
        let read = identified.take_if(|raw| raw.did == did);
        let data = read.unwrap_or_else(|| opened.session.read(did)).data;
        let secret = module.marks_identity(did)
            || is_identification(did)
            || matches!(&data, Ok(data) if data_looks_like_identity(data));
        let (raw, error) = match data {
            Ok(_) if secret => (None, Some(HIDDEN.to_owned())),
            Ok(data) => (Some(hex(&data)), None),
            Err(unread) => (None, Some(unread.reason)),
        };
        identification.push(Identification {
            id: format!("{did:04X}"),
            raw,
            error,
        });
    }
    let mut omitted = Vec::new();
    let mut dids = Vec::new();
    for (&did, zone) in &file.zones {
        // Identity zones are not even read.
        if is_identity(module, did, zone) {
            omitted.push(Omitted {
                zone: format!("{did:04X}"),
                reason: HIDDEN.into(),
            });
        } else {
            dids.push(did);
        }
    }

    let reads: Vec<Raw> = dids.iter().map(|&did| opened.session.read(did)).collect();
    let read = opened.session.close()?;
    let mut saved = Vec::new();
    for raw in reads {
        let zone = format!("{:04X}", raw.did);
        let (data, error) = match raw.data {
            Ok(data) if data_looks_like_identity(&data) => {
                omitted.push(Omitted {
                    zone,
                    reason: HIDDEN.into(),
                });
                continue;
            }
            Ok(data) => (Some(hex(&data)), None),
            Err(unread) => (None, Some(unread.reason)),
        };
        saved.push(Saved {
            zone,
            name: file.zones[&raw.did].name.clone(),
            session: raw.session.map(str::to_owned),
            raw: data,
            error,
        });
    }
    let good = saved.iter().filter(|z| z.raw.is_some()).count();
    if good == 0 {
        let mut error = "no zone could be read, so no backup was written".to_owned();
        if let Some(cleanup) = read.cleanup {
            error = format!("{error}; {cleanup}");
        }
        return Err(error);
    }
    let failed = saved.len() - good;

    let taken_at = now()?;
    let backup = Backup {
        argamak_backup: FORMAT,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        source: read.source,
        profile: config.profile.id.clone(),
        module: module.name.clone(),
        chosen_by: definitions
            .variant
            .as_ref()
            .map(|_| definitions.chosen_by.to_owned()),
        definitions: definitions.variant.clone(),
        identification,
        time: utc(taken_at),
        zones: saved,
        omitted: omitted.clone(),
    };
    let path = backup.write(dir, taken_at)?;
    Ok(Written {
        definitions,
        source: backup.source,
        profile: backup.profile,
        module: backup.module,
        file: path,
        saved: good,
        failed,
        complete: failed == 0 && read.cleanup.is_none(),
        omitted,
        notes: read.notes,
    })
}
