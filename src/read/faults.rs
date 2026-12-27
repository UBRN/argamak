//! Fault codes of the whole car, as every car gives them. "No codes" is said only when every unit
//! that is known to be there gave a complete, empty list.

use super::standard::{ENGINE_SILENT, Obd};
use crate::car::{Answers, Config, ENGINE, ElmError, Request, decode_codes, start};
use crate::common::Source;
use crate::knowledge::CanId;
use crate::link::Transport;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct CodeList {
    /// Whether every control unit gave a complete list.
    pub ok: bool,
    /// An empty list means that no unit has a code. `null` when nothing is
    /// known; when `ok` is false, a list here is incomplete.
    pub codes: Option<Vec<String>>,
    /// Which units are missing from the list and why.
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Faults {
    pub source: Source,
    pub profile: String,
    pub stored: CodeList,
    pub pending: CodeList,
    pub permanent: CodeList,
    pub notes: Vec<String>,
}

/// Judges one list against every unit heard anywhere in the operation.
fn code_list(
    config: &Config,
    source: Source,
    units: &BTreeSet<CanId>,
    reply: Result<Answers, ElmError>,
) -> CodeList {
    let mut answers = match reply {
        Ok(answers) => answers,
        Err(e) => {
            return CodeList {
                ok: false,
                codes: None,
                reason: Some(config.explain_later(source, &e)),
            };
        }
    };
    let mut codes: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for &id in units {
        let found = answers
            .remove(&id)
            .map(|answer| answer.and_then(|message| decode_codes(&message)));
        match found {
            Some(Ok(found)) => {
                for code in found {
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
            Some(Err(e)) => problems.push(format!("control unit {}: {e}", id)),
            None => problems.push(format!("control unit {} did not answer", id)),
        }
    }
    let ok = problems.is_empty();
    CodeList {
        ok,
        codes: (ok || !codes.is_empty()).then_some(codes),
        reason: (!ok).then(|| problems.join("; ")),
    }
}

pub fn faults(config: &Config, transport: Box<dyn Transport>) -> Result<Faults, String> {
    let (elm, _) = start(transport)?;
    let source = elm.source();
    let mut obd = Obd::connect(config, elm)?;
    // All three are read first: a unit may be heard for the first time in the last.
    let [stored, pending, permanent] = [
        Request::stored_codes(),
        Request::pending_codes(),
        Request::permanent_codes(),
    ]
    .map(|request| obd.elm.request(&request));
    let mut units = obd.elm.heard_from().clone();
    units.extend(obd.units.keys());
    // No list is complete without the engine unit.
    units.insert(ENGINE);
    let mut notes = config.notes(source);
    if obd.engine_is_silent() {
        notes.push(ENGINE_SILENT.into());
    }
    let silent = matches!(permanent, Err(ElmError::NoData));
    let list = |reply| code_list(config, source, &units, reply);
    let mut permanent = list(permanent);
    if let Some(reason) = permanent.reason.as_mut().filter(|_| silent) {
        reason.push_str(
            "; many cars do not give permanent codes. Whether there are any is not known",
        );
    }
    Ok(Faults {
        source,
        profile: config.profile.id.clone(),
        stored: list(stored),
        pending: list(pending),
        permanent,
        notes,
    })
}
