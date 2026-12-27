//! The settings of one module as they are now: raw bytes, and decoded where definitions fit.

use super::choice::{Definitions, ZonePlan};
use crate::car::{Config, Memory, Raw, Stray, taken_back};
use crate::common::{Source, ZoneId, hex, parse_zone_id};
use crate::knowledge::definitions::{self, Decoded, Zone};
use crate::knowledge::{Module, VARIANT_IDENTIFIER};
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

/// Takes back what kind of module it is when the module said that once more later. Then nobody knows which
/// definitions fit. Gives the reason for everything that hangs on it; a choice of the person stands.
pub(super) fn kind_in_doubt(
    definitions: &mut Definitions,
    notes: &mut Vec<String>,
    strays: &[Stray],
    module: &Module,
) -> Option<String> {
    if definitions.chosen_by == "profile" {
        return None;
    }
    let unread = taken_back(strays, module, VARIANT_IDENTIFIER)?;
    let why = format!(
        "what kind of module it is (F080) is not known: {}",
        unread.reason
    );
    let by_person = definitions.chosen_by == "person";
    let warning = match by_person {
        true => format!("WARNING: {why}"),
        false => format!(
            "WARNING: {why}. Which zones were read and their names are from {}, and may be wrong",
            definitions.file
        ),
    };
    // A longer command looks more than once.
    if !notes.contains(&warning) {
        notes.push(warning);
    }
    (!by_person).then(|| {
        definitions.variant = None;
        why
    })
}

impl Zones {
    /// Takes back what the module answered once more when the question was over, also in a later part of the
    /// command.
    pub(super) fn take_back(&mut self, strays: &[Stray], module: &Module) {
        for reading in &mut self.zones {
            let did = parse_zone_id(&reading.zone);
            if let Some(unread) = did.and_then(|did| taken_back(strays, module, did)) {
                (reading.ok, reading.masked) = (false, false);
                (reading.raw, reading.fields) = (None, Vec::new());
                reading.reason = Some(unread.reason);
            }
        }
        let doubt = kind_in_doubt(&mut self.definitions, &mut self.notes, strays, module);
        if let Some(why) = doubt {
            for reading in self.zones.iter_mut().filter(|reading| reading.ok) {
                // The bytes are what the module said, whatever they mean.
                reading.ok = false;
                reading.fields.clear();
                if !reading.masked {
                    reading.reason = Some(format!("not decoded: {why}"));
                }
            }
        }
        self.complete &= self.zones.iter().all(|zone| zone.ok);
    }
}

pub fn read_zones(
    config: &Config,
    transport: Box<dyn Transport>,
    plan: ZonePlan,
    show_identity: bool,
) -> Result<Zones, String> {
    read_zones_in(config, transport, plan, show_identity, &Memory::default())
}

/// The same as one step of a longer command.
pub(super) fn read_zones_in(
    config: &Config,
    transport: Box<dyn Transport>,
    plan: ZonePlan,
    show_identity: bool,
    memory: &Memory,
) -> Result<Zones, String> {
    let mut opened = plan.open(config, transport, memory)?;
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
    let closed = opened.session.close()?;
    let mut found = Zones {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: opened.module.name.clone(),
        definitions: opened.definitions,
        session: closed.session(),
        complete: closed.cleanup.is_none() && rest.is_none(),
        zones,
        next_zone: rest.map(|(did, _)| format!("{did:04X}")),
        notes: closed.notes,
    };
    found.take_back(&closed.strays, opened.module);
    let mut fields = found.zones.iter().flat_map(|zone| &zone.fields);
    let decoded = fields.any(|field| field.decoded.is_some());
    let unverified = config.profile.unverified_note();
    found.notes.extend(unverified.filter(|_| decoded));
    if let Some((did, reason)) = rest {
        found.notes.push(format!(
            "{reason}: the rest, from zone {did:04X}, was not read"
        ));
    }
    Ok(found)
}
