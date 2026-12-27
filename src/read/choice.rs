//! Which definitions a module is read with. A module that comes in several kinds is identified first:
//! the definitions of another kind give believable wrong values.

use crate::car::{Config, Memory, Raw, Session};
use crate::common::{ZoneId, hex, parse_zone_id};
use crate::knowledge::definitions::{self, ZoneFile, zone_file};
use crate::knowledge::{Module, VARIANT_IDENTIFIER, Variant};
use crate::link::Transport;
use serde::Serialize;

use super::Stop;

/// The definitions a result was decoded with, and who chose them.
#[derive(Clone, Debug, Serialize)]
pub struct Definitions {
    pub file: String,
    /// The kind of module, for modules that come in several.
    pub variant: Option<String>,
    /// "profile" (the module has one file), "identification" or "person".
    pub chosen_by: &'static str,
}

struct Candidate<'a> {
    variant: Option<&'a Variant>,
    name: &'a str,
    /// Or why this file cannot be used: it blocks only the unit that needs it.
    file: Result<ZoneFile, String>,
}

/// Where a long read starts and ends. By default it reads everything.
#[derive(Default)]
pub struct Limit {
    /// The first zone id to read.
    pub from: Option<ZoneId>,
    /// About how many characters of zones one result holds.
    pub characters: Option<usize>,
    pub stop: Option<Stop>,
}

/// What to read from a module, checked before anything is opened.
pub struct ZonePlan<'a> {
    module: &'a Module,
    /// The one file, or the files the identification chooses from.
    candidates: Vec<Candidate<'a>>,
    named: bool,
    zone: Option<ZoneId>,
    notes: Vec<String>,
    limit: Limit,
}

impl ZonePlan<'_> {
    pub fn limited(mut self, limit: Limit) -> Self {
        self.limit = limit;
        self
    }
}

pub fn plan_zones<'a>(
    config: &'a Config,
    module_name: &str,
    zone: Option<&str>,
) -> Result<ZonePlan<'a>, String> {
    let module = config.profile.module(module_name)?;
    let load = |variant: Option<&'a Variant>, name: &'a str| Candidate {
        variant,
        name,
        file: zone_file(config.zones_dir.as_deref(), module, name),
    };
    let wanted = config.definitions.as_deref();
    // The person may have named the kind of another module of this car.
    let elsewhere = |name: &str| config.profile.modules.iter().any(|m| m.has_variant(name));
    let mut named = false;
    let mut notes = Vec::new();
    let candidates: Vec<Candidate> = match &module.zone_file {
        Some(name) => vec![load(None, name)],
        None if module.variants.is_empty() => {
            return Err(format!("module {} has no zone definitions", module.name));
        }
        None => {
            let mut variants: Vec<&Variant> = module.variants.iter().collect();
            if let Some(wanted) = wanted {
                if module.has_variant(wanted) {
                    variants.retain(|v| v.name.eq_ignore_ascii_case(wanted));
                    named = true;
                } else if !elsewhere(wanted) {
                    return Err(format!(
                        "module {} has these definitions: {}",
                        module.name,
                        module.variant_names()
                    ));
                }
            }
            variants
                .into_iter()
                .map(|v| load(Some(v), &v.zone_file))
                .collect()
        }
    };
    if wanted.is_some() && !named {
        notes.push(format!(
            "--definitions names no kind of module {}; not used for it",
            module.name
        ));
    }
    if candidates.iter().all(|c| c.file.is_err()) {
        // Then nothing can be decoded, whatever the unit turns out to be.
        let first = candidates.into_iter().find_map(|c| c.file.err());
        return Err(first.unwrap_or_else(|| not_defined(module)));
    }
    let zone = match zone {
        None => None,
        Some(text) => {
            let did = parse_zone_id(text).ok_or("a zone id is four hex digits, like F190")?;
            // A file that cannot be read may define it.
            let may_define = |c: &Candidate| match &c.file {
                Ok(file) => file.zones.contains_key(&did),
                Err(_) => true,
            };
            if !candidates.iter().any(may_define) {
                return Err(not_defined(module));
            }
            Some(did)
        }
    };
    Ok(ZonePlan {
        module,
        candidates,
        named,
        zone,
        notes,
        limit: Limit::default(),
    })
}

fn not_defined(module: &Module) -> String {
    format!(
        "that zone is not in the definitions of module {}",
        module.name
    )
}

/// Stands before the bytes of a unit that nobody knows, for whoever has to leave them out.
pub(super) const BYTES: &str = "; its bytes: ";

pub(super) fn unread_kind(reason: &str) -> String {
    format!("F080 could not be read ({reason})")
}

/// What the module says it is, or why that is not known. The second part is
/// for the person: it holds the raw bytes.
pub(super) fn identify_variant<'a>(module: &'a Module, raw: &Raw) -> Result<&'a Variant, String> {
    match &raw.data {
        Err(unread) => Err(unread_kind(&unread.reason)),
        Ok(data) => module.variant_of(data).ok_or_else(|| {
            let shown = match definitions::data_looks_like_identity(data) {
                true => "hidden".to_owned(),
                false => hex(data),
            };
            format!("F080 matches no known kind{BYTES}{shown}")
        }),
    }
}

/// An open module with its definitions chosen.
pub(super) struct Opened<'a> {
    pub module: &'a Module,
    pub session: Session<'a>,
    pub definitions: Definitions,
    pub file: ZoneFile,
    /// The zones to read.
    pub dids: Vec<ZoneId>,
    /// What was read to tell the variants apart.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "only a backup asks for it")
    )]
    pub identified: Option<Raw>,
    pub limit: Limit,
}

impl<'a> ZonePlan<'a> {
    /// Opens the module and, where it comes in several kinds, identifies it
    /// before any zone is read.
    pub(super) fn open(
        mut self,
        config: &'a Config,
        transport: Box<dyn Transport>,
        memory: &Memory,
    ) -> Result<Opened<'a>, String> {
        let module = self.module;
        let mut session = Session::open_in(config, transport, module, memory)?;
        session.notes.append(&mut self.notes);
        let mut identified_by = None;
        let (index, chosen_by) = if module.variants.is_empty() {
            (0, "profile")
        } else {
            let raw = session.read(VARIANT_IDENTIFIER);
            let identified = identify_variant(module, identified_by.insert(raw));
            if self.named {
                let first = self.candidates.first().and_then(|c| c.variant);
                let named = &first.map(|v| v.name.as_str());
                match identified {
                    Ok(unit) if Some(unit.name.as_str()) != *named => session.notes.push(format!(
                        "WARNING: the unit identifies itself as {}, but {} was named; values may \
                         be wrong",
                        unit.name,
                        named.unwrap_or_default()
                    )),
                    Ok(_) => {}
                    Err(reason) => session.notes.push(format!("not identified: {reason}")),
                }
                (0, "person")
            } else {
                let found = identified.and_then(|unit| {
                    let same = |c: &Candidate| c.variant.is_some_and(|v| v.name == unit.name);
                    let found = self.candidates.iter().position(same);
                    found.ok_or_else(|| format!("there are no definitions for a {}", unit.name))
                });
                match found {
                    Ok(index) => (index, "identification"),
                    Err(reason) => {
                        return Err(session.give_up(format!(
                            "module {} was not identified, so nothing is decoded: {reason}. Name \
                             the kind with --definitions ({})",
                            module.name,
                            module.variant_names()
                        )));
                    }
                }
            }
        };
        if index >= self.candidates.len() {
            return Err(session.give_up(not_defined(module)));
        }
        let chosen = self.candidates.swap_remove(index);
        let file = match chosen.file {
            Ok(file) => file,
            Err(reason) => return Err(session.give_up(reason)),
        };
        for other in &self.candidates {
            if let Err(reason) = &other.file {
                session
                    .notes
                    .push(format!("not needed for this unit, but broken: {reason}"));
            }
        }
        let from = self.limit.from.unwrap_or(0);
        let dids: Vec<ZoneId> = match self.zone {
            None => file.zones.range(from..).map(|(did, _)| *did).collect(),
            Some(did) => vec![did],
        };
        if dids.is_empty() || !dids.iter().all(|did| file.zones.contains_key(did)) {
            return Err(session.give_up(not_defined(module)));
        }
        Ok(Opened {
            module,
            session,
            definitions: Definitions {
                file: chosen.name.to_owned(),
                variant: chosen.variant.map(|v| v.name.clone()),
                chosen_by,
            },
            file,
            dids,
            identified: identified_by,
            limit: self.limit,
        })
    }
}
