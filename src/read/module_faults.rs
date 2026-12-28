//! Fault codes of exactly one module. There is no scan over all of them: on related cars a scan that
//! reached the brakes has raised warnings.

use crate::car::{
    Closed, Config, FAULT_MASK, Heard, Memory, ModuleCode, Session, Unread, module_list,
};
use crate::common::Source;
use crate::knowledge::Module;
use crate::link::Transport;
use serde::Serialize;

#[derive(Serialize)]
pub struct ModuleFaults {
    pub source: Source,
    pub profile: String,
    pub module: String,
    /// "extended" if the module had to be asked for it.
    pub session: &'static str,
    /// The status bits asked for, two hex digits: active now or stored.
    pub status_mask: String,
    /// Whether the module can report both, and gave the same list in two readings.
    pub ok: bool,
    /// Codes that more than one reading gave. An empty list means the module has no such code. `null`
    /// when nothing is known; when `ok` is false, a list here is incomplete.
    pub codes: Option<Vec<ModuleCode>>,
    /// Codes that came, but not in two readings. They may be there, and are no reason to believe the list.
    pub seen_once: Vec<ModuleCode>,
    /// How often the list was read. A safety module is asked twice at most.
    pub readings: usize,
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
    let memory = Memory::default();
    ModuleReadings::read(config, Ok(transport), module, &memory).judged(&memory.heard())
}

/// The list of one module as it was read. What it is worth depends on everything that the command hears, so
/// a longer command judges it again whenever it gives or keeps something.
pub(super) struct ModuleReadings<'a> {
    config: &'a Config,
    module: &'a Module,
    readings: Vec<Result<Vec<u8>, Unread>>,
    /// `None` when the module could not be asked at all.
    closed: Option<Closed>,
}

impl<'a> ModuleReadings<'a> {
    pub fn read(
        config: &'a Config,
        link: Result<Box<dyn Transport>, String>,
        module: &'a Module,
        memory: &Memory,
    ) -> ModuleReadings<'a> {
        let session = link.and_then(|link| Session::open_in(config, link, module, memory));
        let (readings, closed) = match session {
            Ok(mut session) => (session.read_codes(), Some(session.leave())),
            Err(reason) => {
                let unread = Unread {
                    reason,
                    error: None,
                };
                (vec![Err(unread)], None)
            }
        };
        ModuleReadings {
            config,
            module,
            readings,
            closed,
        }
    }

    /// What it says after everything that was `heard`. An error means that nothing at all is known.
    pub fn judged(&self, heard: &Heard) -> Result<ModuleFaults, String> {
        let list = module_list(&self.readings, &heard.strays, self.module.rx);
        let closed = self.closed.as_ref();
        if let Some(unread) = list.failed {
            let Some(closed) = closed else {
                return Err(unread.reason);
            };
            return Err(closed.after(closed.silent.clone().unwrap_or_else(|| {
                format!(
                    "fault codes of module {} not read: {}",
                    self.module.name, unread.reason
                )
            })));
        }
        let mut notes = closed.map(|end| end.notes.clone()).unwrap_or_default();
        if list.left_out > 0 {
            notes.push(format!(
                "codes that are neither active nor stored, left out: {}",
                list.left_out
            ));
        }
        let mut judged = list.judged;
        let ended = closed.and_then(|end| end.ended.clone());
        let reasons = [judged.reason, ended].into_iter().flatten();
        judged.reason = reasons.reduce(|one, other| format!("{one}; {other}"));
        let ok = judged.reason.is_none();
        Ok(ModuleFaults {
            source: closed.map_or_else(|| self.config.target.source(), |end| end.source),
            profile: self.config.profile.id.clone(),
            module: self.module.name.clone(),
            session: closed.map_or("default", Closed::session),
            status_mask: format!("{FAULT_MASK:02X}"),
            ok,
            codes: (ok || !judged.codes.is_empty()).then_some(judged.codes),
            seen_once: judged.seen_once,
            readings: list.readings,
            reason: judged.reason,
            cleanup: closed.and_then(|end| end.cleanup.clone()),
            notes,
        })
    }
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

/// Each module that a person names, once. A safety module that is named twice is not read twice as often.
pub(super) fn each_once<'a>(
    config: &'a Config,
    names: &[String],
) -> Result<Vec<&'a Module>, String> {
    let mut found: Vec<&Module> = Vec::new();
    for name in names {
        let module = config.profile.module(name)?;
        if !found.iter().any(|one| one.name == module.name) {
            found.push(module);
        }
    }
    Ok(found)
}
