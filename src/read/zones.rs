//! The settings of one module as they are now: raw bytes, and decoded where definitions fit.

use super::choice::{Definitions, ZonePlan};
use crate::car::{Config, Raw};
use crate::common::{Source, ZoneId, hex};
use crate::knowledge::Module;
use crate::knowledge::definitions::{self, Decoded, Zone};
use crate::link::Transport;
use serde::Serialize;

#[derive(Serialize)]
pub struct ZoneReading {
    pub zone: String,
    pub name: String,
    pub ok: bool,
    /// "default" or "extended": the session the request was made in.
    pub session: Option<&'static str>,
    pub identity: bool,
    pub masked: bool,
    pub raw: Option<String>,
    pub fields: Vec<Decoded>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Zones {
    pub source: Source,
    pub profile: String,
    pub module: String,
    pub definitions: Definitions,
    /// "extended" if the module had to be asked for it.
    pub session: &'static str,
    pub complete: bool,
    pub zones: Vec<ZoneReading>,
    /// Where to go on, when one call did not read all of them.
    pub next_zone: Option<String>,
    pub notes: Vec<String>,
}

pub(super) const HIDDEN: &str = "hidden: may identify the car or a person";

/// Whether an answer must stay hidden: by its number, by its definition when there is one, or by
/// what came. Every operation that shows or saves bytes of a module asks this.
pub(super) fn holds_identity(
    module: &Module,
    did: ZoneId,
    zone: Option<&Zone>,
    data: Option<&[u8]>,
) -> bool {
    module.marks_identity(did)
        || definitions::is_identification(did)
        || zone.is_some_and(|zone| zone.looks_like_identity(did))
        || data.is_some_and(definitions::data_looks_like_identity)
}

fn present(module: &Module, zone: &Zone, raw: Raw, show_identity: bool) -> ZoneReading {
    let data = raw.data.as_deref().ok();
    let identity = holds_identity(module, raw.did, Some(zone), data);
    let mut reading = ZoneReading {
        zone: format!("{:04X}", raw.did),
        name: zone.name.clone(),
        ok: raw.data.is_ok(),
        session: raw.session,
        identity,
        masked: false,
        raw: None,
        fields: Vec::new(),
        reason: None,
    };
    match raw.data {
        Err(unread) => reading.reason = Some(unread.reason),
        Ok(_) if identity && !show_identity => {
            reading.masked = true;
            reading.reason = Some(HIDDEN.into());
        }
        Ok(data) => {
            reading.raw = Some(hex(&data));
            reading.fields = zone.decode(&data);
        }
    }
    reading
}

pub fn read_zones(
    config: &Config,
    transport: Box<dyn Transport>,
    plan: ZonePlan,
    show_identity: bool,
) -> Result<Zones, String> {
    let mut opened = plan.open(config, transport)?;
    let mut zones: Vec<ZoneReading> = Vec::new();
    let mut characters = 0_usize;
    let mut rest = None;
    // At least one zone is read, so that going on always gets further.
    for &did in &opened.dids {
        let stop = opened.limit.stop.as_ref().and_then(|stop| stop());
        if let Some(reason) = stop.filter(|_| !zones.is_empty()) {
            rest = Some((did, reason));
            break;
        }
        let Some(zone) = opened.file.zones.get(&did) else {
            continue; // the plan holds only zones of this file
        };
        let raw = opened.session.read(did);
        let reading = present(opened.module, zone, raw, show_identity);
        let length = serde_json::to_string(&reading).map_or(0, |text| text.len());
        characters = length.saturating_add(characters);
        let full = opened
            .limit
            .characters
            .is_some_and(|most| characters > most);
        if full && !zones.is_empty() {
            rest = Some((did, "one result holds no more"));
            break;
        }
        zones.push(reading);
    }
    let mut closed = opened.session.close()?;
    let decoded = zones
        .iter()
        .flat_map(|z| &z.fields)
        .any(|f| f.decoded.is_some());
    closed
        .notes
        .extend(config.profile.unverified_note().filter(|_| decoded));
    let next_zone = rest.map(|(did, reason)| {
        let next = format!("{did:04X}");
        closed.notes.push(format!(
            "{reason}: the rest, from zone {next}, was not read"
        ));
        next
    });
    Ok(Zones {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: opened.module.name.clone(),
        definitions: opened.definitions,
        session: if closed.extended {
            "extended"
        } else {
            "default"
        },
        complete: closed.cleanup.is_none() && next_zone.is_none() && zones.iter().all(|z| z.ok),
        zones,
        next_zone,
        notes: closed.notes,
    })
}
