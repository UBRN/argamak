//! Fault codes of exactly one module. There is no scan over all of them: on related cars a scan that
//! reached the brakes has raised warnings.

use crate::car::{Config, FAULT_MASK, ModuleCode, Request, Session, decode_module_codes};
use crate::common::Source;
use crate::knowledge::Module;
use crate::link::Transport;
use serde::Serialize;

#[derive(Serialize)]
pub struct ModuleFaults {
    pub source: Source,
    pub profile: String,
    pub module: String,
    /// The status bits asked for, two hex digits: active now or stored.
    pub status_mask: String,
    /// Whether the module can report both.
    pub ok: bool,
    /// An empty list means the module has no such code. `null` when nothing is
    /// known; when `ok` is false, a list here is incomplete.
    pub codes: Option<Vec<ModuleCode>>,
    pub reason: Option<String>,
    /// Why the module may not be back in its default session. It is also one of the notes.
    #[serde(skip)]
    pub cleanup: Option<String>,
    pub notes: Vec<String>,
}

pub fn module_faults(
    config: &Config,
    transport: Box<dyn Transport>,
    module_name: &str,
) -> Result<ModuleFaults, String> {
    let module = plan_faults(config, module_name)?;
    let mut session = Session::open(config, transport, module)?;
    let (_, reply) = session.request(&Request::module_codes());
    let closed = session.close()?;
    let failed = |reason: String| {
        let mut text = format!("fault codes of module {} not read: {reason}", module.name);
        if let Some(cleanup) = &closed.cleanup {
            text = format!("{text}; {cleanup}");
        }
        text
    };
    let message = reply.map_err(|unread| failed(unread.reason))?;
    let (reported, codes) = decode_module_codes(&message).map_err(|e| failed(e.to_string()))?;
    let (codes, others): (Vec<_>, Vec<_>) = codes
        .into_iter()
        .partition(|code| code.active || code.stored);
    let mut notes = closed.notes;
    if !others.is_empty() {
        notes.push(format!(
            "codes that are neither active nor stored, left out: {}",
            others.len()
        ));
    }
    let ok = reported & FAULT_MASK == FAULT_MASK;
    let reason = (!ok).then(|| {
        format!(
            "the module reports status bits {reported:02X} only, so it cannot say whether codes \
             are active (01) and stored (08)"
        )
    });
    Ok(ModuleFaults {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: module.name.clone(),
        status_mask: format!("{FAULT_MASK:02X}"),
        ok,
        codes: (ok || !codes.is_empty()).then_some(codes),
        reason,
        cleanup: closed.cleanup,
        notes,
    })
}

/// The module whose codes may be read, checked before anything is opened.
pub fn plan_faults<'a>(config: &'a Config, module_name: &str) -> Result<&'a Module, String> {
    let module = config.profile.module(module_name)?;
    if !module.codes {
        return Err(format!(
            "fault codes are not offered for module {}: it gives identification only",
            module.name
        ));
    }
    Ok(module)
}
