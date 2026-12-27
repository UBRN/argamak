//! Manufacturer modules, one at a time: identification, zones and fault codes.

use crate::elm::{Elm, ElmError};
use crate::guard::{FAULT_MASK, Request};
use crate::obd::{self, ModuleCode};
use crate::ops::{Config, Source, hex, start};
use crate::profile::{Module, VARIANT_IDENTIFIER, Variant};
use crate::transport::{AtCommand, CanId, Transport};
use crate::zones::{self, Decoded, Zone, ZoneFile, clean};
use serde::Serialize;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

// ---- definitions ---------------------------------------------------------------------------

fn find_files(dir: &Path, name: &str, depth: u32, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth > 0 {
            find_files(&entry.path(), name, depth - 1, found);
        } else if kind.is_file() && entry.file_name() == name {
            found.push(entry.path());
        }
    }
}

/// Reads a file from outside, but never more than the limit.
pub(crate) fn read_bounded(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(zones::MAX_FILE_BYTES + 1)
                .read_to_string(&mut text)
        })
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if text.len() as u64 > zones::MAX_FILE_BYTES {
        return Err(format!("{} is too large", path.display()));
    }
    Ok(text)
}

/// Reads one definition file of a module from the checkout the user gave.
pub fn zone_file(dir: Option<&Path>, module: &Module, name: &str) -> Result<ZoneFile, String> {
    let dir = dir.ok_or(
        "no zone definitions: give --zones-dir or ARGAMAK_ZONES_DIR (a PyPSADiag checkout)",
    )?;
    let mut found = Vec::new();
    // PyPSADiag keeps the files in json/<family>/.
    find_files(dir, name, 3, &mut found);
    let path = match &found[..] {
        [path] => path,
        [] => return Err(format!("{name} not found under {}", dir.display())),
        _ => {
            return Err(format!(
                "{name} exists more than once under {}",
                dir.display()
            ));
        }
    };
    let file = load_definitions(dir, path)?;
    if !file.tx.eq_ignore_ascii_case(&module.tx) || !file.rx.eq_ignore_ascii_case(&module.rx) {
        return Err(format!(
            "{name} is for addresses {}/{}, not {}/{}",
            file.tx, file.rx, module.tx, module.rx
        ));
    }
    Ok(file)
}

/// Parses a definition file and what it includes from the checkout at `root`.
pub fn load_definitions(root: &Path, path: &Path) -> Result<ZoneFile, String> {
    let text = read_bounded(path)?;
    let at = |e: String| format!("{}: {e}", path.display());
    let mut file = zones::parse_zone_file(&text).map_err(at)?;
    if let Some(include) = file.include.take() {
        let shown = clean(&include);
        let inside = Path::new(&include)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !inside {
            return Err(at(format!("it includes a file outside: {shown}")));
        }
        let included = root.join(&include);
        if !included.is_file() {
            return Err(at(format!(
                "it includes {shown}, which is not under {}; give the root of the checkout",
                root.display()
            )));
        }
        file.add_included(&read_bounded(&included)?).map_err(at)?;
    }
    Ok(file)
}

pub fn is_identity(module: &Module, did: u16, zone: &Zone) -> bool {
    module.marks_identity(did) || zone.looks_like_identity(did)
}

// ---- the connection to one module -------------------------------------------------------------

/// Silent requests in a row after which the rest is not tried.
const GIVE_UP_AFTER: u32 = 5;

/// A module leaves the extended session after five seconds without a request.
/// Renew it with a second to spare.
const SESSION_LIMIT: Duration = Duration::from_secs(4);

/// What one module said for one request or identifier.
pub(crate) struct Raw {
    pub did: u16,
    pub session: Option<&'static str>,
    pub data: Result<Vec<u8>, String>,
}

/// How a module was left.
pub(crate) struct Closed {
    pub source: Source,
    pub extended: bool,
    /// Why the module may not be back in its default session.
    pub cleanup: Option<String>,
    pub notes: Vec<String>,
}

/// Whether the error means that nothing at all came back from the module.
/// A damaged or refusing reply is still a reply.
fn nothing_from_module(error: &ElmError) -> bool {
    !matches!(
        error,
        ElmError::Negative(_)
            | ElmError::Pending
            | ElmError::Truncated
            | ElmError::Garbled
            | ElmError::Mismatch
            | ElmError::Empty
            | ElmError::BufferFull
    )
}

pub(crate) struct Session<'a> {
    config: &'a Config,
    module: &'a Module,
    source: Source,
    elm: Elm,
    rx: CanId,
    extended: bool,
    /// When the last request the module answered was sent. Its five seconds
    /// run from no later than that, however late the answer was read.
    heard: Instant,
    asked_extended: bool,
    answered: bool,
    silent: u32,
    /// Why nothing more is asked.
    stopped: Option<String>,
    last_error: Option<ElmError>,
    pub notes: Vec<String>,
}

impl<'a> Session<'a> {
    pub fn open(
        config: &'a Config,
        transport: Box<dyn Transport>,
        module: &'a Module,
    ) -> Result<Session<'a>, String> {
        let id = |text: &str| CanId::parse(text).ok_or("the profile has a bad CAN address");
        let (tx, rx) = (id(&module.tx)?, id(&module.rx)?);
        let (mut elm, _) = start(transport)?;
        let mut commands = Vec::new();
        if tx.is_extended() {
            commands.extend([
                AtCommand::ProtocolCan500Extended,
                AtCommand::Header(tx),
                AtCommand::CanPriority(tx),
            ]);
        } else {
            commands.push(AtCommand::Header(tx));
        }
        commands.extend([
            AtCommand::ReceiveFilter(rx),
            AtCommand::FlowControlHeader(tx),
            AtCommand::FlowControlData,
            AtCommand::FlowControlOn,
            AtCommand::FixedTiming,
            AtCommand::LongTimeout,
        ]);
        for command in commands {
            elm.configure(command).map_err(|e| e.to_string())?;
        }
        let source = elm.source();
        Ok(Session {
            config,
            module,
            source,
            elm,
            rx,
            extended: false,
            heard: Instant::now(),
            asked_extended: false,
            answered: false,
            silent: 0,
            stopped: None,
            last_error: None,
            notes: config.notes(source),
        })
    }

    fn ask(&mut self, request: &Request) -> Result<Vec<u8>, ElmError> {
        let sent = Instant::now();
        let reply = self.elm.request_from(self.rx, request);
        if !reply.as_ref().is_err_and(nothing_from_module) {
            self.heard = sent;
        }
        reply
    }

    /// Opens the extended session again if the module may have left it.
    fn keep_session(&mut self) -> Result<(), String> {
        if !self.extended || self.heard.elapsed() < SESSION_LIMIT {
            return Ok(());
        }
        match self.ask(&Request::extended_session()) {
            Ok(_) => Ok(()),
            Err(e) => {
                // A plain refusal is certain; anything else is not.
                if !matches!(e, ElmError::Negative(_)) {
                    self.elm.abandon();
                }
                Err(format!("the extended session could not be kept: {e}"))
            }
        }
    }

    /// One request, in the default session unless the module refuses it there.
    /// Gives the session used and the positive reply.
    fn request(&mut self, request: &Request) -> (Option<&'static str>, Result<Vec<u8>, String>) {
        if self.stopped.is_none() {
            self.stopped = self.keep_session().err();
        }
        if let Some(reason) = &self.stopped {
            return (None, Err(format!("not tried: {reason}")));
        }
        let mut reply = self.ask(request);
        // Refusals that the extended session may lift.
        let refused = matches!(
            reply,
            Err(ElmError::Negative(0x22 | 0x31 | 0x33 | 0x7E | 0x7F))
        );
        if refused && !self.asked_extended {
            self.asked_extended = true;
            match self.ask(&Request::extended_session()) {
                Ok(_) => {
                    self.extended = true;
                    match self.keep_session() {
                        Ok(()) => reply = self.ask(request),
                        Err(reason) => self.stopped = Some(reason),
                    }
                }
                Err(e @ ElmError::Negative(_)) => self
                    .notes
                    .push(format!("the extended session was not opened: {e}")),
                Err(e) => {
                    let unknown = format!("it is not known whether the session opened: {e}");
                    self.notes.push(unknown.clone());
                    self.stopped = Some(unknown);
                    self.elm.abandon();
                }
            }
        }
        let session = if self.extended { "extended" } else { "default" };
        if reply.as_ref().is_err_and(nothing_from_module) {
            self.silent += 1;
        } else {
            self.answered = true;
            self.silent = 0;
        }
        if let Err(e) = &reply {
            self.last_error = Some(e.clone());
            if e.is_fatal() {
                self.stopped.get_or_insert_with(|| e.to_string());
            } else if self.silent >= GIVE_UP_AFTER {
                self.stopped = Some(format!("{GIVE_UP_AFTER} requests in a row got no answer"));
            }
        }
        let reply = reply.map_err(|e| self.config.explain(self.source, &e));
        (Some(session), reply)
    }

    pub fn read(&mut self, did: u16) -> Raw {
        let (session, reply) = self.request(&Request::read_identifier(did));
        Raw {
            did,
            session,
            data: reply.map(|message| message[3..].to_vec()),
        }
    }

    /// Closes and gives the reason for reading nothing, with what went wrong
    /// on the way out.
    fn give_up(self, reason: String) -> String {
        match self.close() {
            Err(silent) => silent,
            Ok(closed) => match closed.cleanup {
                Some(cleanup) => format!("{reason}; {cleanup}"),
                None => reason,
            },
        }
    }

    /// Leaves the module as it was found; it would also fall back by itself.
    /// A module that never answered is an error.
    pub fn close(mut self) -> Result<Closed, String> {
        let mut cleanup = None;
        if self.extended
            && let Err(e) = self.ask(&Request::default_session())
        {
            let text = format!("the return to the default session is not confirmed: {e}");
            self.notes.push(text.clone());
            cleanup = Some(text);
        }
        if !self.answered {
            let error = self.last_error.unwrap_or(ElmError::NoData);
            let mut text = format!(
                "module {} did not answer: {}",
                self.module.name,
                self.config.explain(self.source, &error)
            );
            if let Some(cleanup) = cleanup {
                text = format!("{text}; {cleanup}");
            }
            return Err(text);
        }
        Ok(Closed {
            source: self.source,
            extended: self.extended,
            cleanup,
            notes: self.notes,
        })
    }
}

// ---- which definitions ------------------------------------------------------------------------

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
    file: ZoneFile,
}

/// What to read from a module, checked before anything is opened.
pub struct ZonePlan<'a> {
    module: &'a Module,
    /// The one file, or the files the identification chooses from.
    candidates: Vec<Candidate<'a>>,
    named: bool,
    zone: Option<u16>,
    note: Option<String>,
}

pub fn plan_zones<'a>(
    config: &'a Config,
    module_name: &str,
    zone: Option<&str>,
) -> Result<ZonePlan<'a>, String> {
    let module = config.profile.module(module_name)?;
    let load = |variant: Option<&'a Variant>, name: &'a str| {
        let file = zone_file(config.zones_dir.as_deref(), module, name)?;
        Ok::<_, String>(Candidate {
            variant,
            name,
            file,
        })
    };
    let wanted = config.definitions.as_deref();
    let mut named = false;
    let mut note = None;
    let candidates = match &module.zone_file {
        Some(name) => {
            if wanted.is_some() {
                note = Some(format!(
                    "--definitions is for modules that come in several kinds; not used for {}",
                    module.name
                ));
            }
            vec![load(None, name)?]
        }
        None if module.variants.is_empty() => {
            return Err(format!("module {} has no zone definitions", module.name));
        }
        None => {
            let mut variants: Vec<&Variant> = module.variants.iter().collect();
            if let Some(wanted) = wanted {
                variants.retain(|v| v.name.eq_ignore_ascii_case(wanted));
                named = true;
                if variants.is_empty() {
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
                .collect::<Result<_, _>>()?
        }
    };
    let zone = match zone {
        None => None,
        Some(text) => {
            let did =
                zones::parse_zone_id(text).ok_or("a zone id is four hex digits, like F190")?;
            if !candidates.iter().any(|c| c.file.zones.contains_key(&did)) {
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
        note,
    })
}

fn not_defined(module: &Module) -> String {
    format!(
        "that zone is not in the definitions of module {}",
        module.name
    )
}

/// What the module says it is, or why that is not known. The second part is
/// for the person: it holds the raw bytes.
fn identify_variant<'a>(module: &'a Module, raw: &Raw) -> Result<&'a Variant, String> {
    match &raw.data {
        Err(reason) => Err(format!("F080 could not be read ({reason})")),
        Ok(data) => module.variant_of(data).ok_or_else(|| {
            let shown = match zones::data_looks_like_identity(data) {
                true => "hidden".to_owned(),
                false => hex(data),
            };
            format!("F080 matches no known kind; its bytes: {shown}")
        }),
    }
}

/// An open module with its definitions chosen.
pub(crate) struct Opened<'a> {
    pub module: &'a Module,
    pub session: Session<'a>,
    pub definitions: Definitions,
    pub file: ZoneFile,
    /// The zones to read.
    pub dids: Vec<u16>,
    /// What was read to tell the variants apart.
    pub identified: Option<Raw>,
}

impl<'a> ZonePlan<'a> {
    /// Opens the module and, where it comes in several kinds, identifies it
    /// before any zone is read.
    pub(crate) fn open(
        mut self,
        config: &'a Config,
        transport: Box<dyn Transport>,
    ) -> Result<Opened<'a>, String> {
        let module = self.module;
        let mut session = Session::open(config, transport, module)?;
        session.notes.extend(self.note.take());
        let mut identified_by = None;
        let (index, chosen_by) = if module.variants.is_empty() {
            (0, "profile")
        } else {
            let raw = session.read(VARIANT_IDENTIFIER);
            let identified = identify_variant(module, identified_by.insert(raw));
            if self.named {
                let named = &self.candidates[0].variant.map(|v| v.name.as_str());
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
                let found = identified.map(|unit| {
                    let same = |c: &Candidate| c.variant.is_some_and(|v| v.name == unit.name);
                    self.candidates.iter().position(same).unwrap_or_default()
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
        let chosen = self.candidates.swap_remove(index);
        let dids: Vec<u16> = match self.zone {
            None => chosen.file.zones.keys().copied().collect(),
            Some(did) => vec![did],
        };
        if dids.is_empty() || !dids.iter().all(|did| chosen.file.zones.contains_key(did)) {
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
            file: chosen.file,
            dids,
            identified: identified_by,
        })
    }
}

// ---- zones --------------------------------------------------------------------------------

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
    pub notes: Vec<String>,
}

const HIDDEN: &str = "hidden: may identify the car or a person";

fn present(module: &Module, zone: &Zone, raw: Raw, show_identity: bool) -> ZoneReading {
    let found_in_data = matches!(&raw.data, Ok(data) if zones::data_looks_like_identity(data));
    let identity = is_identity(module, raw.did, zone) || found_in_data;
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
        Err(reason) => reading.reason = Some(reason),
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

pub fn read_zones(
    config: &Config,
    transport: Box<dyn Transport>,
    plan: ZonePlan,
    show_identity: bool,
) -> Result<Zones, String> {
    let mut opened = plan.open(config, transport)?;
    let reads: Vec<Raw> = opened
        .dids
        .iter()
        .map(|&did| opened.session.read(did))
        .collect();
    let closed = opened.session.close()?;
    let zones: Vec<ZoneReading> = reads
        .into_iter()
        .map(|raw| {
            let zone = &opened.file.zones[&raw.did];
            present(opened.module, zone, raw, show_identity)
        })
        .collect();
    Ok(Zones {
        source: closed.source,
        profile: config.profile.id.clone(),
        module: opened.module.name.clone(),
        definitions: opened.definitions,
        session: if closed.extended {
            "extended"
        } else {
            "default"
        },
        complete: closed.cleanup.is_none() && zones.iter().all(|z| z.ok),
        zones,
        notes: closed.notes,
    })
}

// ---- identification --------------------------------------------------------------------------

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
    let dids = module
        .identify
        .iter()
        .filter_map(|did| zones::parse_zone_id(did));
    let mut session = Session::open(config, transport, module)?;
    let reads: Vec<Raw> = dids.map(|did| session.read(did)).collect();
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
            let secret = module.marks_identity(raw.did)
                || zones::is_identification(raw.did)
                || matches!(&raw.data, Ok(data) if zones::data_looks_like_identity(data));
            let masked = raw.data.is_ok() && secret && !show_identity;
            let ok = raw.data.is_ok();
            let (shown, reason) = match raw.data {
                Err(reason) => (None, Some(reason)),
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
        notes: closed.notes,
    })
}

// ---- fault codes of one module ---------------------------------------------------------------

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
    pub notes: Vec<String>,
}

/// Reads the fault codes of exactly one module. There is no scan over all.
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
    let message = reply.map_err(failed)?;
    let (reported, codes) =
        obd::decode_module_codes(&message).map_err(|e| failed(e.to_string()))?;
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
        notes: closed.notes,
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
