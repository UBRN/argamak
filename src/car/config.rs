//! What a client works with, fixed when it starts, and what to tell a person when a real car stays
//! silent.

use super::elm::Elm;
use super::error::ElmError;
use crate::common::Source;
use crate::knowledge::Profile;
use crate::link::{Target, Transport};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub target: Target,
    pub profile: Profile,
    /// The person's copy of PyPSADiag.
    pub zones_dir: Option<PathBuf>,
    /// The kind of a module that comes in several, named by the person.
    pub definitions: Option<String>,
}

impl Config {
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
    Elm::start(transport).map_err(|e| {
        format!("the adapter did not answer as expected: {e}. Check power, pairing and port")
    })
}
