//! Results of reading as text for a terminal. Each function also says whether everything that was
//! asked for was read.

use crate::car::ModuleCode;
use crate::common::{clean, hex};
use crate::knowledge::Module;
use crate::knowledge::definitions::Decoded;
use crate::read::{
    Check, Diff, Faults, FullSummary, Identified, Live, ModuleFaults, Ports, Profiles, SEEN_ONCE,
    Status, TestReport, Written, Zones,
};

pub fn notes(out: &mut String, notes: &[String]) {
    for note in notes {
        say!(out, "note: {}", clean(note));
    }
}

pub fn profiles(p: &Profiles) -> (String, bool) {
    let mut out = format!("source: {}\n", p.source.word());
    for family in &p.profiles {
        say!(out, "{} ({}): {}", family.id, family.status, family.name);
        say!(out, "  {}", family.notes);
        if family.id == p.chosen.id {
            modules(&mut out, &p.chosen.modules);
        } else if !family.modules.is_empty() {
            say!(out, "  modules: {}", family.modules.join(", "));
        }
    }
    out.push_str("to see the modules and settings of one: argamak --profile ID profiles\n");
    (out, true)
}

fn modules(out: &mut String, modules: &[Module]) {
    for m in modules {
        let address = m.address.map(|byte| format!(", address byte {byte:02X}"));
        say!(
            out,
            "  module {}: {}, {}/{}{}",
            m.name,
            m.label,
            m.tx,
            m.rx,
            address.unwrap_or_default()
        );
        for kind in m.variants.iter().filter(|kind| !kind.settings.is_empty()) {
            let name = &kind.name;
            say!(out, "    settings of the kind {name}, simulator only:");
            for s in &kind.settings {
                let (zone, choices) = (s.zone, s.choice_names());
                say!(out, "      {zone:04X} {}: {} ({choices})", s.name, s.label);
            }
        }
    }
}

pub fn ports(p: &Ports) -> (String, bool) {
    let mut out = format!("source: {}\n", p.source.word());
    if p.ports.is_empty() {
        out.push_str("no serial ports found\n");
    }
    for port in &p.ports {
        match &port.note {
            Some(note) => say!(out, "{}  {} ({note})", port.path, port.kind),
            None => say!(out, "{}  {}", port.path, port.kind),
        }
    }
    if let Some(adapters) = &p.bluetooth_le {
        if adapters.is_empty() {
            out.push_str("no Bluetooth LE adapters found");
            // Tells a missing adapter from Bluetooth that does not work.
            match p.other_bluetooth_devices {
                Some(others @ 1..) => say!(
                    out,
                    ", but {others} other devices, so Bluetooth works: is the adapter plugged in, and is \
                     no phone connected to it?"
                ),
                _ => say!(
                    out,
                    ", and no other device either: is Bluetooth switched on and allowed?"
                ),
            }
        }
        for name in adapters {
            say!(out, "ble: {name}");
        }
    }
    (out, true)
}

pub fn status(s: &Status) -> (String, bool) {
    let mut out = format!("source: {}\nprofile: {}\n", s.source.word(), s.profile);
    if let Some(port) = &s.port {
        say!(out, "port: {}", clean(port));
    }
    say!(out, "adapter: {}", s.adapter);
    if !s.control_units.is_empty() {
        say!(out, "control units: {}", s.control_units.join(" "));
    }
    match (s.voltage, &s.voltage_reason) {
        (Some(volts), _) => say!(out, "voltage: {volts} V"),
        (None, reason) => say!(out, "voltage: ERROR {}", reason.as_deref().unwrap_or("")),
    }
    match &s.car_reason {
        None => say!(
            out,
            "car: answers ({})",
            s.protocol.as_deref().unwrap_or_default()
        ),
        Some(reason) => say!(out, "car: ERROR {reason}"),
    }
    notes(&mut out, &s.notes);
    (out, s.car_answers && s.voltage.is_some())
}

pub fn faults(f: &Faults) -> (String, bool) {
    let mut out = format!("source: {}\n", f.source.word());
    let lists = [
        ("stored", &f.stored),
        ("pending", &f.pending),
        ("permanent", &f.permanent),
    ];
    for (name, list) in lists {
        let reason = list.reason.as_deref().unwrap_or_default();
        let codes = list.codes.as_ref().map(|codes| codes.join(" "));
        let once = match list.seen_once.is_empty() {
            true => None,
            false => Some(format!("{}, {SEEN_ONCE}", list.seen_once.join(" "))),
        };
        let line = match (codes, once) {
            (Some(codes), _) if list.ok && codes.is_empty() => "no codes".into(),
            (Some(codes), _) if list.ok => codes,
            (None, None) => format!("ERROR {reason}"),
            (None, Some(once)) => format!("NOT KNOWN, but {once} ({reason})"),
            (Some(codes), None) => format!("INCOMPLETE {codes} ({reason})"),
            (Some(codes), Some(once)) => format!("INCOMPLETE {codes}; {once} ({reason})"),
        };
        say!(out, "{name}: {line}");
    }
    notes(&mut out, &f.notes);
    (out, lists.iter().all(|(_, list)| list.ok))
}

pub fn module_faults(f: &ModuleFaults) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, session: {}, status mask {}\n",
        f.source.word(),
        f.profile,
        f.module,
        f.session,
        f.status_mask
    );
    let reason = f.reason.as_deref().unwrap_or_default();
    match &f.codes {
        None if f.seen_once.is_empty() => say!(out, "ERROR {reason}"),
        None => say!(out, "NOT KNOWN ({reason})"),
        Some(codes) if f.ok && codes.is_empty() => out.push_str("no codes\n"),
        Some(_) if f.ok => {}
        Some(_) => say!(out, "INCOMPLETE ({reason})"),
    }
    let mut show = |code: &ModuleCode, once: &str| {
        let flags = [(code.active, "active now"), (code.stored, "stored")];
        let flags = flags
            .into_iter()
            .filter_map(|(set, word)| set.then_some(word));
        let flags = match flags.collect::<Vec<_>>().join(", ") {
            none if none.is_empty() => "neither active nor stored".to_owned(),
            flags => flags,
        };
        say!(
            out,
            "{} ({}): {flags} (status {}){once}",
            code.code,
            hex(&code.bytes),
            code.status
        );
    };
    for code in f.codes.iter().flatten() {
        show(code, "");
    }
    for code in &f.seen_once {
        show(code, &format!(", {SEEN_ONCE}"));
    }
    notes(&mut out, &f.notes);
    (out, f.ok)
}

pub fn identified(i: &Identified) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, session: {}\n",
        i.source.word(),
        i.profile,
        i.module,
        i.session
    );
    for one in &i.identifiers {
        let reason = one.reason.as_deref().unwrap_or("");
        match &one.raw {
            Some(raw) => say!(out, "{}: {raw}", one.id),
            None if one.masked => say!(out, "{}: {reason} (--show-identity shows it)", one.id),
            None => say!(out, "{}: ERROR {reason}", one.id),
        }
    }
    if let Some(variant) = &i.variant {
        say!(out, "variant: {variant}");
    }
    if let Some(reason) = &i.variant_reason {
        say!(out, "variant: not identified: {reason}");
    }
    notes(&mut out, &i.notes);
    (out, i.complete && i.variant_reason.is_none())
}

pub fn live(l: &Live) -> (String, bool) {
    let mut out = format!("source: {}\n", l.source.word());
    for r in &l.readings {
        let reason = r.reason.as_deref().unwrap_or("");
        let unit = r.control_unit.as_deref().unwrap_or_default();
        match (r.min, r.mean, r.max) {
            (Some(min), Some(mean), Some(max)) => say!(
                out,
                "{} [{unit}]: mean {mean} {} (min {min}, max {max}, count {})",
                r.name,
                r.unit,
                r.count
            ),
            _ if r.state == "unsupported" => say!(out, "{}: unsupported", r.name),
            _ => say!(out, "{}: ERROR {reason}", r.name),
        }
        if r.count > 0 && r.failed > 0 {
            say!(out, "  {} readings failed: {reason}", r.failed);
        }
    }
    notes(&mut out, &l.notes);
    (out, l.complete)
}

fn shown(value: &Decoded) -> String {
    match &value.decoded {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => format!("not decoded ({})", value.reason.as_deref().unwrap_or("")),
    }
}

pub fn zones(z: &Zones) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, session: {}\ndefinitions: {}, chosen by {}\n",
        z.source.word(),
        z.profile,
        z.module,
        z.session,
        clean(&z.definitions.file),
        z.definitions.chosen_by
    );
    for zone in &z.zones {
        let session = zone.session.map(|session| format!(" [{session}]"));
        let session = session.unwrap_or_default();
        say!(out, "{} {}{session}", zone.zone, zone.name);
        let reason = zone.reason.as_deref().unwrap_or("");
        if !zone.ok {
            say!(out, "  ERROR {reason}");
        } else if zone.masked {
            say!(out, "  {reason} (--show-identity shows it)");
        } else {
            say!(out, "  raw: {}", zone.raw.as_deref().unwrap_or(""));
            for field in &zone.fields {
                say!(out, "  {}: {}", field.name, shown(field));
            }
        }
    }
    notes(&mut out, &z.notes);
    (out, z.complete)
}

pub fn written(w: &Written) -> (String, bool) {
    let mut out = format!(
        "source: {}\nwritten: {}\ndefinitions: {}, chosen by {}\nsession: {}\nzones saved: {}, failed: {}\n",
        w.source.word(),
        clean(&w.file.display().to_string()),
        clean(&w.definitions.file),
        w.definitions.chosen_by,
        w.session,
        w.saved,
        w.failed
    );
    for omitted in &w.omitted {
        say!(out, "omitted {}: {}", omitted.zone, omitted.reason);
    }
    notes(&mut out, &w.notes);
    (out, w.complete)
}

pub fn diff(d: &Diff) -> (String, bool) {
    let mut out = format!(
        "source: {} (first {} {}, second {} {})\n{} zones compared, {} changed\n",
        d.source,
        d.source_a.word(),
        d.time_a,
        d.source_b.word(),
        d.time_b,
        d.compared,
        d.changes.len()
    );
    for change in &d.changes {
        match &change.name {
            Some(name) => {
                say!(out, "{} {name}", change.zone);
            }
            None => {
                say!(out, "{}", change.zone);
            }
        }
        if change.masked {
            out.push_str("  changed (hidden: identity data)\n");
            continue;
        }
        let raw = |side: &Option<String>| side.clone().unwrap_or_default();
        say!(
            out,
            "  raw: {} -> {}",
            raw(&change.before),
            raw(&change.after)
        );
        for field in &change.fields {
            let (before, after) = (shown(&field.before), shown(&field.after));
            say!(out, "  {}: {before} -> {after}", field.name);
        }
    }
    for skipped in &d.not_compared {
        say!(out, "{} NOT COMPARED: {}", skipped.zone, skipped.reason);
    }
    if !d.never_saved.is_empty() {
        let zones = d.never_saved.join(", ");
        say!(out, "never saved, so not compared (identity data): {zones}");
    }
    notes(&mut out, &d.notes);
    (out, d.not_compared.is_empty())
}

/// How a full reading went. What was read is in the file only.
pub fn full(f: &FullSummary) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}\nwritten: {}\n",
        f.source.word(),
        f.profile,
        clean(&f.file.display().to_string())
    );
    for part in &f.parts {
        let reason = part
            .reason
            .as_deref()
            .map(|reason| format!(" ({})", clean(reason)));
        say!(
            out,
            "{}: {}{}{}",
            part.what,
            part.state,
            part.session
                .map(|session| format!(", {session} session"))
                .unwrap_or_default(),
            reason.unwrap_or_default()
        );
    }
    notes(&mut out, &f.notes);
    (out, f.complete)
}

/// A test report. What did not answer is a finding, not a failure of the command.
pub fn report(r: &TestReport) -> (String, bool) {
    let given = |value: &Option<String>| match value {
        Some(text) => clean(text),
        None => "NOT GIVEN, please add it".into(),
    };
    let mut out = format!(
        "Argamak test report\nargamak {} on {}\nsource: {}\ncar: {}\nmodel year: {}\n\
         adapter: {}\nconnection: {}\nprofile: {}\n",
        r.version,
        r.computer,
        r.source.word(),
        given(&r.about.car),
        given(&r.about.year.map(|year| year.to_string())),
        given(&r.about.adapter),
        r.connection,
        r.profile
    );
    let (good, bad): (Vec<&Check>, Vec<&Check>) = r.checks.iter().partition(|c| c.answered);
    for (title, checks) in [("answered", good), ("did not answer", bad)] {
        say!(out, "\n{title}:");
        if checks.is_empty() {
            out.push_str("  nothing\n");
        }
        for check in checks {
            say!(out, "  {}: {}", check.what, clean(&check.detail));
        }
    }
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::Source;
    use crate::read::CodeList;

    fn list(codes: Option<&[&str]>, seen_once: &[&str], readings: usize) -> CodeList {
        let texts = |codes: &[&str]| codes.iter().map(ToString::to_string).collect();
        let ok = codes.is_some() && seen_once.is_empty();
        CodeList {
            ok,
            codes: codes.map(texts),
            seen_once: texts(seen_once),
            readings,
            reason: (!ok).then(|| "why".into()),
        }
    }

    #[test]
    fn a_code_that_came_once_is_shown_as_that_and_the_list_is_not_known() {
        let (text, whole) = faults(&Faults {
            source: Source::Vehicle,
            profile: "generic-obd".into(),
            stored: list(None, &["P0171", "P0420"], 3),
            pending: list(Some(&["P0301"]), &["P0302"], 3),
            permanent: list(None, &["P0171"], 1),
            notes: Vec::new(),
        });
        assert_eq!(
            text,
            "source: vehicle\n\
             stored: NOT KNOWN, but P0171 P0420, seen, though not in two readings (why)\n\
             pending: INCOMPLETE P0301; P0302, seen, though not in two readings (why)\n\
             permanent: NOT KNOWN, but P0171, seen, though not in two readings (why)\n"
        );
        assert!(!whole);
    }

    #[test]
    fn a_code_of_a_module_that_came_once_is_shown_as_that() {
        let code = |code: &str, bytes: [u8; 3]| ModuleCode {
            bytes,
            code: code.into(),
            status: "08".into(),
            active: false,
            stored: true,
            doubtful: false,
        };
        let mut found = ModuleFaults {
            source: Source::Vehicle,
            profile: "psa-aee2010".into(),
            module: "abs".into(),
            session: "default",
            status_mask: "09".into(),
            ok: false,
            codes: None,
            seen_once: vec![code("C1234-56", [0x52, 0x34, 0x56])],
            readings: 2,
            reason: Some("why".into()),
            cleanup: None,
            notes: Vec::new(),
        };
        let lines = |found: &ModuleFaults| {
            let (text, whole) = module_faults(found);
            assert!(!whole);
            text.lines().skip(2).map(str::to_owned).collect::<Vec<_>>()
        };
        let once = "C1234-56 (52 34 56): stored (status 08), seen, though not in two readings";
        assert_eq!(lines(&found), ["NOT KNOWN (why)", once]);
        found.codes = Some(vec![code("U0100-00", [0xC1, 0, 0])]);
        let sure = "U0100-00 (C1 00 00): stored (status 08)";
        assert_eq!(lines(&found), ["INCOMPLETE (why)", sure, once]);
    }
}
