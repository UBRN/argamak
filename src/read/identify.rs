//! What one module says it is.

use super::choice::identify_variant;
use super::zones::{HIDDEN, holds_identity};
use crate::car::{Config, Raw, Session};
use crate::common::{Source, ZoneId, hex};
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
    read_identifiers(config, transport, module, &module.identify, show_identity)
}

pub(super) fn read_identifiers(
    config: &Config,
    transport: Box<dyn Transport>,
    module: &Module,
    dids: &[ZoneId],
    show_identity: bool,
) -> Result<Identified, String> {
    let mut session = Session::open(config, transport, module)?;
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
    Ok(Identified {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: module.name.clone(),
        complete: closed.cleanup.is_none() && identifiers.iter().all(|i| i.ok),
        identifiers,
        variant,
        variant_reason,
        cleanup: closed.cleanup,
        notes: closed.notes,
    })
}
