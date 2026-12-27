//! What a full reading is written as, and what of it may be shown. Everything in it stays beside the
//! reason for what is missing.

use super::super::choice::BYTES;
use super::super::faults::NOT_YET;
use super::super::{Faults, Identified, ModuleFaults, Status, Zones};
use super::meaning::Reply;
use crate::common::Source;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// The number of this form of the file.
pub(super) const FORMAT: u32 = 1;

/// One part of the reading.
#[derive(Serialize)]
pub struct Part<T> {
    /// "whole", "incomplete", "not read", or "not offered" when there was nothing to ask for.
    pub state: &'static str,
    /// What is missing, and why.
    pub reason: Option<String>,
    pub data: Option<T>,
}

impl<T> Part<T> {
    pub(super) fn not_read(reason: String) -> Part<T> {
        Part {
            state: "not read",
            reason: Some(reason),
            data: None,
        }
    }

    pub(super) fn not_offered(reason: String) -> Part<T> {
        Part {
            state: "not offered",
            ..Part::not_read(reason)
        }
    }

    /// A result, of which `missing` says what it lacks.
    pub(super) fn new(
        read: Result<T, String>,
        missing: impl FnOnce(&T) -> Option<String>,
    ) -> Part<T> {
        match read {
            Err(reason) => Part::not_read(reason),
            Ok(data) => {
                let reason = missing(&data);
                Part {
                    state: if reason.is_none() {
                        "whole"
                    } else {
                        "incomplete"
                    },
                    reason,
                    data: Some(data),
                }
            }
        }
    }

    /// Looks at the data once more after `change`, as [`Part::new`] does.
    pub(super) fn again(
        &mut self,
        change: impl FnOnce(&mut T),
        missing: impl FnOnce(&T) -> Option<String>,
    ) {
        if let Some(mut data) = self.data.take() {
            change(&mut data);
            *self = Part::new(Ok(data), missing);
        }
    }

    fn went(&self, what: &str) -> Went {
        Went {
            what: what.to_owned(),
            state: self.state,
            // The bytes of a unit that nobody knows are for the file only.
            reason: self.reason.as_ref().map(|reason| {
                let shown = reason.split_once(BYTES).map(|(shown, _)| shown);
                shown.unwrap_or(reason).to_owned()
            }),
            session: None,
        }
    }
}

/// The start of a reading: what a file holds that was not finished.
impl<T> Default for Part<T> {
    fn default() -> Part<T> {
        Part::not_read(NOT_YET.into())
    }
}

#[derive(Serialize)]
pub struct ModuleRead {
    pub module: String,
    /// What the unit is, with its serial number.
    pub identification: Part<Identified>,
    pub faults: Part<ModuleFaults>,
    pub settings: Part<Zones>,
}

#[derive(Serialize)]
pub struct FullRead {
    pub argamak_full_read: u32,
    pub version: &'static str,
    pub source: Source,
    /// UTC, when the reading started.
    pub time: String,
    pub connection: &'static str,
    pub profile: String,
    /// False when the reading was broken off.
    pub finished: bool,
    pub adapter: Part<Status>,
    pub faults: Part<Faults>,
    /// The warning light and which self-tests are done.
    pub warning_light: Part<Vec<Reply>>,
    pub live: Part<Vec<Reply>>,
    pub freeze_frame: Part<Vec<Reply>>,
    pub vehicle: Part<Vec<Reply>>,
    pub test_results: Part<Vec<Reply>>,
    pub modules: Vec<ModuleRead>,
}

/// How one part went, without what was read.
#[derive(Serialize)]
pub struct Went {
    pub what: String,
    pub state: &'static str,
    pub reason: Option<String>,
    /// The session a named module was asked in; `null` for the rest, and when nothing was read.
    pub session: Option<&'static str>,
}

/// What may be shown of a full reading: what was read and what was not.
#[derive(Serialize)]
pub struct FullSummary {
    pub source: Source,
    pub profile: String,
    pub file: PathBuf,
    pub complete: bool,
    pub parts: Vec<Went>,
    /// What a person has to know about the adapter and the car.
    pub notes: Vec<String>,
}

impl FullRead {
    pub fn summary(&self, file: &Path) -> FullSummary {
        let mut parts = vec![
            self.adapter.went("adapter and car"),
            self.faults.went("fault codes"),
            self.warning_light.went("warning light and self-tests"),
            self.live.went("live values"),
            self.freeze_frame.went("freeze frame"),
            self.vehicle.went("vehicle number and calibrations"),
            self.test_results.went("test results"),
        ];
        for one in &self.modules {
            let name = &one.module;
            parts.extend([
                Went {
                    session: one.identification.data.as_ref().map(|found| found.session),
                    ..one.identification.went(&format!("{name}, identification"))
                },
                Went {
                    session: one.faults.data.as_ref().map(|found| found.session),
                    ..one.faults.went(&format!("{name}, fault codes"))
                },
                Went {
                    session: one.settings.data.as_ref().map(|found| found.session),
                    ..one.settings.went(&format!("{name}, settings"))
                },
            ]);
        }
        let complete = |one: &Went| matches!(one.state, "whole" | "not offered");
        FullSummary {
            source: self.source,
            profile: self.profile.clone(),
            file: file.to_owned(),
            complete: self.finished && parts.iter().all(complete),
            parts,
            notes: self
                .adapter
                .data
                .iter()
                .flat_map(|state| state.notes.clone())
                .collect(),
        }
    }
}
