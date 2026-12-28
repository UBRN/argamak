//! What one module says it is.

use super::choice::{identify_variant, unread_kind};
use super::zones::{HIDDEN, holds_identity};
use crate::car::{Config, Memory, Raw, Session, Stray, taken_back};
use crate::common::{Source, ZoneId, hex, parse_zone_id};
use crate::knowledge::{Module, VARIANT_IDENTIFIER};
use crate::link::Transport;
use serde::Serialize;

#[derive(Serialize)]
pub struct Identifier {
    pub id: String,
    pub ok: bool,
    pub session: Option<&'static str>,
    pub masked: bool,
    pub raw: Option<String>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Identified {
    pub source: Source,
    pub profile: String,
    pub module: String,
    /// "extended" if the module had to be asked for it.
    pub session: &'static str,
    pub identifiers: Vec<Identifier>,
    /// The kind of module, for modules that come in several and only when the
    /// module shows it.
    pub variant: Option<String>,
    pub variant_reason: Option<String>,
    pub complete: bool,
    /// Why the module may not be back in its default session. It is also one of the notes.
    #[serde(skip)]
    pub cleanup: Option<String>,
    pub notes: Vec<String>,
}

/// The module that can be identified, checked before anything is opened.
pub fn plan_identify<'a>(config: &'a Config, module_name: &str) -> Result<&'a Module, String> {
    let module = config.profile.module(module_name)?;
    if module.identify.is_empty() {
        return Err(format!(
            "no identification is defined for module {}",
            module.name
        ));
    }
    Ok(module)
}

/// Reads the identification identifiers the profile lists for one module.
pub fn identify(
    config: &Config,
    transport: Box<dyn Transport>,
    module_name: &str,
    show_identity: bool,
) -> Result<Identified, String> {
    let module = plan_identify(config, module_name)?;
    let (dids, memory) = (&module.identify, Memory::default());
    read_identifiers(config, transport, module, dids, show_identity, &memory)
}

impl Identified {
    /// Takes back what the module answered once more when the question was over, also in a later part of the
    /// command.
    pub(super) fn take_back(&mut self, strays: &[Stray], module: &Module) {
        for one in &mut self.identifiers {
            let Some(did) = parse_zone_id(&one.id) else {
                continue; // it was made from a number
            };
            let Some(unread) = taken_back(strays, module, did) else {
                continue;
            };
            if did == VARIANT_IDENTIFIER && !module.variants.is_empty() {
                self.variant = None;
                self.variant_reason = Some(unread_kind(&unread.reason));
            }
            (one.ok, one.masked, one.raw) = (false, false, None);
            one.reason = Some(unread.reason);
            self.complete = false;
        }
    }
}

pub(super) fn read_identifiers(
    config: &Config,
    transport: Box<dyn Transport>,
    module: &Module,
    dids: &[ZoneId],
    show_identity: bool,
    memory: &Memory,
) -> Result<Identified, String> {
    let mut session = Session::open_in(config, transport, module, memory)?;
    let reads: Vec<Raw> = dids.iter().map(|&did| session.read(did)).collect();
    let closed = session.close()?;

    let (mut variant, mut variant_reason) = (None, None);
    let shows = reads.iter().find(|raw| raw.did == VARIANT_IDENTIFIER);
    if let Some(raw) = shows.filter(|_| !module.variants.is_empty()) {
        match identify_variant(module, raw) {
            Ok(found) => variant = Some(found.name.clone()),
            Err(reason) => variant_reason = Some(reason),
        }
    }
    let identifiers: Vec<Identifier> = reads
        .into_iter()
        .map(|raw| {
            let secret = holds_identity(module, raw.did, None, raw.data.as_deref().ok());
            let masked = raw.data.is_ok() && secret && !show_identity;
            let ok = raw.data.is_ok();
            let (shown, reason) = match raw.data {
                Err(unread) => (None, Some(unread.reason)),
                Ok(_) if masked => (None, Some(HIDDEN.to_owned())),
                Ok(data) => (Some(hex(&data)), None),
            };
            Identifier {
                id: format!("{:04X}", raw.did),
                ok,
                session: raw.session,
                masked,
                raw: shown,
                reason,
            }
        })
        .collect();
    let mut found = Identified {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: module.name.clone(),
        session: closed.session(),
        complete: closed.doubt().is_none() && identifiers.iter().all(|i| i.ok),
        identifiers,
        variant,
        variant_reason,
        cleanup: closed.doubt(),
        notes: closed.notes,
    };
    found.take_back(&closed.strays, module);
    Ok(found)
}
