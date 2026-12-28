//! What a client works with, fixed when it starts, and what to tell a person when a real car stays
//! silent.

use super::elm::Elm;
use super::error::ElmError;
use super::memory::Memory;
use crate::common::Source;
use crate::knowledge::{Module, Profile};
use crate::link::{Target, Transport};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub target: Target,
    pub profile: Profile,
    /// The person's copy of PyPSADiag.
    pub zones_dir: Option<PathBuf>,
    /// The kind of a module that comes in several, named by the person.
    pub definitions: Option<String>,
    /// The modules whose extended session a person allowed. A safety module does not get it even when it
    /// stands here.
    pub special_session: BTreeSet<String>,
}

impl Config {
    /// Notes that a person allowed the extended session of this module.
    pub fn allow_special_session(&mut self, module: &str) -> Result<(), String> {
        let module = self.profile.module(module)?;
        if module.safety {
            return Err(format!(
                "{} is a safety unit; its extended session is never opened",
                module.name
            ));
        }
        let name = module.name.clone();
        self.special_session.insert(name);
        Ok(())
    }

    /// Whether the extended session of this module may be opened.
    pub(super) fn may_extend(&self, module: &Module) -> bool {
        !module.safety && self.special_session.contains(&module.name)
    }

    /// What a person can do about a refusal that the extended session may lift, or that it did not lift.
    pub(super) fn about_session(
        &self,
        module: &Module,
        extended: bool,
        error: &ElmError,
    ) -> String {
        let name = &module.name;
        match error {
            ElmError::Negative(0x22 | 0x31 | 0x33 | 0x7E | 0x7F) => {}
            _ => return String::new(),
        }
        if module.safety {
            ". The extended session of a safety unit is never opened".into()
        } else if extended {
            ", in the extended session".into()
        } else if self.may_extend(module) {
            ", and the extended session was not opened".into()
        } else {
            format!(
                ". It was asked in its default session. If the owner of the car agrees, \
                 --special-session {name} (over MCP: special_session) lets it be asked in its extended one"
            )
        }
    }

    /// Shown with every result from a real car.
    pub fn notes(&self, source: Source) -> Vec<String> {
        match &self.profile.serial_note {
            Some(note) if source == Source::Vehicle => vec![note.clone()],
            _ => Vec::new(),
        }
    }

    /// An error with the likely reasons, when a real car stayed silent.
    pub fn explain(&self, source: Source, error: &ElmError) -> String {
        if !silent_car(source, error) {
            return error.to_string();
        }
        let mut text = format!("{error}. Possible causes: ignition off, adapter not seated");
        if let Some(note) = &self.profile.serial_note {
            text.push_str(". The wiring may also be the cause (not certain): ");
            text.push_str(note);
        }
        text
    }
}

impl Config {
    /// The same for a module that has never answered.
    pub(super) fn explain_module(
        &self,
        module: &Module,
        source: Source,
        error: &ElmError,
    ) -> String {
        let text = self.explain(source, error);
        match module.address.is_some() && silent_car(source, error) {
            true => format!(
                "{}. An adapter that accepts the address command without using it looks the same (some cheap \
                 copies do that); standard fault codes and live values still work then",
                text.trim_end_matches('.')
            ),
            false => text,
        }
    }

    /// The same for a connection on which somebody has answered before: silence is then no sign of the
    /// ignition or the wiring.
    pub fn explain_later(&self, source: Source, error: &ElmError) -> String {
        match error {
            ElmError::NoData => {
                "no answer to this request (NO DATA), although others were answered".into()
            }
            _ => self.explain(source, error),
        }
    }
}

/// Whether a real car gave nothing at all to work with.
pub fn silent_car(source: Source, error: &ElmError) -> bool {
    let silent = matches!(
        error,
        ElmError::NoData | ElmError::UnableToConnect | ElmError::CanError | ElmError::Timeout
    );
    silent && source == Source::Vehicle
}

/// Sets up the adapter. Gives its own name with it.
pub fn start<T: Transport + ?Sized>(transport: Box<T>) -> Result<(Elm<T>, String), String> {
    start_in(transport, &Memory::default())
}

/// The same for one of several connections of a command, which share a memory.
pub fn start_in<T: Transport + ?Sized>(
    transport: Box<T>,
    memory: &Memory,
) -> Result<(Elm<T>, String), String> {
    Elm::start_in(transport, memory).map_err(|e| {
        format!("the adapter did not answer as expected: {e}. Check power, pairing and port")
    })
}
