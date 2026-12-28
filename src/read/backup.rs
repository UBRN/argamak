//! Saving the raw zones of one module to a new file.

use super::choice::{Definitions, plan_zones};
use super::zones::{holds_identity, kind_in_doubt};
use crate::car::{Config, Memory, Raw, taken_back};
use crate::common::{Source, hex, now, utc};
use crate::link::Transport;
use crate::store::backup::{Backup, FORMAT, Identification, Omitted, Saved};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Written {
    pub source: Source,
    pub profile: String,
    pub module: String,
    /// "extended" if the module had to be asked for it.
    pub session: &'static str,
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
    let mut opened = plan.open(config, transport, &Memory::default())?;
    let (module, file) = (opened.module, &opened.file);
    let mut definitions = opened.definitions;

    let mut identified = opened.identified.take();
    let mut identify = |&did| {
        let read = identified.take_if(|raw| raw.did == did);
        read.unwrap_or_else(|| opened.session.read(did))
    };
    let mut identities: Vec<Raw> = module.identify.iter().map(&mut identify).collect();
    let mut omitted = Vec::new();
    let mut wanted = Vec::new();
    for (&did, zone) in &file.zones {
        // Identity zones are not even read.
        if holds_identity(module, did, Some(zone), None) {
            omitted.push(Omitted {
                zone: format!("{did:04X}"),
                reason: HIDDEN.into(),
            });
        } else {
            wanted.push((did, &zone.name));
        }
    }

    let mut read_one = |(did, name)| (opened.session.read(did), name);
    let mut reads: Vec<(Raw, &String)> = wanted.into_iter().map(&mut read_one).collect();
    let mut read = opened.session.close()?;
    for raw in reads.iter_mut().map(|(raw, _)| raw).chain(&mut identities) {
        if let Some(unread) = taken_back(&read.strays, module, raw.did) {
            raw.data = Err(unread);
        }
    }
    let doubt = kind_in_doubt(&mut definitions, &mut read.notes, &read.strays, module);
    let identification = identities.into_iter().map(|one| {
        let secret = holds_identity(module, one.did, None, one.data.as_deref().ok());
        let (raw, error) = match one.data {
            Ok(_) if secret => (None, Some(HIDDEN.to_owned())),
            Ok(data) => (Some(hex(&data)), None),
            Err(unread) => (None, Some(unread.reason)),
        };
        Identification {
            id: format!("{:04X}", one.did),
            raw,
            error,
        }
    });
    let identification = identification.collect();
    let mut saved = Vec::new();
    for (raw, name) in reads {
        let zone = format!("{:04X}", raw.did);
        let (data, error) = match raw.data {
            Ok(data) if holds_identity(module, raw.did, None, Some(&data)) => {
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
            name: name.clone(),
            session: raw.session.map(str::to_owned),
            raw: data,
            error,
        });
    }
    let good = saved.iter().filter(|z| z.raw.is_some()).count();
    if good == 0 {
        // Often all have the same reason, which is said once.
        let mut reasons: Vec<&str> = saved.iter().filter_map(|z| z.error.as_deref()).collect();
        reasons.sort_unstable();
        reasons.dedup();
        let mut error = "no zone could be read, so no backup was written".to_owned();
        if !reasons.is_empty() {
            error = format!("{error}: {}", reasons.join("; "));
        }
        return Err(read.after(error));
    }
    let failed = saved.iter().filter(|z| z.raw.is_none()).count();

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
        session: read.session(),
        file: path,
        saved: good,
        failed,
        complete: failed == 0 && read.doubt().is_none() && doubt.is_none(),
        omitted,
        notes: read.notes,
    })
}
