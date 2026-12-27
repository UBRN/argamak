//! Results of reading as text for a terminal. Each function also says whether everything that was
//! asked for was read.

use crate::common::clean;
use crate::knowledge::Module;
use crate::knowledge::definitions::Decoded;
use crate::read::{
    Check, Diff, Faults, Identified, Live, ModuleFaults, Ports, Profiles, Status, TestReport,
    Written, Zones,
};
use std::fmt::Write as _;

pub fn notes(out: &mut String, notes: &[String]) {
    for note in notes {
        let _ = writeln!(out, "note: {}", clean(note));
    }
}

pub fn profiles(p: &Profiles) -> (String, bool) {
    let mut out = format!("source: {}\n", p.source.word());
    for family in &p.profiles {
        let _ = writeln!(out, "{} ({}): {}", family.id, family.status, family.name);
        let _ = writeln!(out, "  {}", family.notes);
        if family.id == p.chosen.id {
            modules(&mut out, &p.chosen.modules);
        } else if !family.modules.is_empty() {
            let _ = writeln!(out, "  modules: {}", family.modules.join(", "));
        }
    }
    out.push_str("to see the modules and settings of one: argamak --profile ID profiles\n");
    (out, true)
}

fn modules(out: &mut String, modules: &[Module]) {
    for m in modules {
        let _ = writeln!(out, "  module {}: {}, {}/{}", m.name, m.label, m.tx, m.rx);
        for kind in m.variants.iter().filter(|kind| !kind.settings.is_empty()) {
            let name = &kind.name;
            let _ = writeln!(out, "    settings of the kind {name}, simulator only:");
            for s in &kind.settings {
                let (zone, choices) = (s.zone, s.choice_names());
                let _ = writeln!(out, "      {zone:04X} {}: {} ({choices})", s.name, s.label);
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
        let _ = match &port.note {
            Some(note) => writeln!(out, "{}  {} ({note})", port.path, port.kind),
            None => writeln!(out, "{}  {}", port.path, port.kind),
        };
    }
    if let Some(adapters) = &p.bluetooth_le {
        if adapters.is_empty() {
            out.push_str("no Bluetooth LE adapters found\n");
        }
        for name in adapters {
            let _ = writeln!(out, "ble: {name}");
        }
    }
    (out, true)
}

pub fn status(s: &Status) -> (String, bool) {
    let mut out = format!("source: {}\nprofile: {}\n", s.source.word(), s.profile);
    if let Some(port) = &s.port {
        let _ = writeln!(out, "port: {}", clean(port));
    }
    let _ = writeln!(out, "adapter: {}", s.adapter);
    if !s.control_units.is_empty() {
        let _ = writeln!(out, "control units: {}", s.control_units.join(" "));
    }
    let _ = match (s.voltage, &s.voltage_reason) {
        (Some(volts), _) => writeln!(out, "voltage: {volts} V"),
        (None, reason) => writeln!(out, "voltage: ERROR {}", reason.as_deref().unwrap_or("")),
    };
    let _ = match &s.car_reason {
        None => writeln!(
            out,
            "car: answers ({})",
            s.protocol.as_deref().unwrap_or_default()
        ),
        Some(reason) => writeln!(out, "car: ERROR {reason}"),
    };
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
        let line = match codes {
            Some(codes) if list.ok && codes.is_empty() => "no codes".into(),
            Some(codes) if list.ok => codes,
            Some(codes) => format!("INCOMPLETE {codes} ({reason})"),
            None => format!("ERROR {reason}"),
        };
        let _ = writeln!(out, "{name}: {line}");
    }
    notes(&mut out, &f.notes);
    (out, lists.iter().all(|(_, list)| list.ok))
}

pub fn module_faults(f: &ModuleFaults) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, status mask {}\n",
        f.source.word(),
        f.profile,
        f.module,
        f.status_mask
    );
    let reason = f.reason.as_deref().unwrap_or_default();
    match &f.codes {
        None => {
            let _ = writeln!(out, "ERROR {reason}");
        }
        Some(codes) => {
            if f.ok && codes.is_empty() {
                out.push_str("no codes\n");
            }
            if !f.ok {
                let _ = writeln!(out, "INCOMPLETE ({reason})");
            }
            for code in codes {
                let flags: Vec<&str> = [(code.active, "active now"), (code.stored, "stored")]
                    .into_iter()
                    .filter_map(|(set, word)| set.then_some(word))
                    .collect();
                let flags = flags.join(", ");
                let _ = writeln!(out, "{}: {flags} (status {})", code.code, code.status);
            }
        }
    }
    notes(&mut out, &f.notes);
    (out, f.ok)
}

pub fn identified(i: &Identified) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}\n",
        i.source.word(),
        i.profile,
        i.module
    );
    for one in &i.identifiers {
        let reason = one.reason.as_deref().unwrap_or("");
        let _ = match &one.raw {
            Some(raw) => writeln!(out, "{}: {raw}", one.id),
            None if one.masked => writeln!(out, "{}: {reason} (--show-identity shows it)", one.id),
            None => writeln!(out, "{}: ERROR {reason}", one.id),
        };
    }
    if let Some(variant) = &i.variant {
        let _ = writeln!(out, "variant: {variant}");
    }
    if let Some(reason) = &i.variant_reason {
        let _ = writeln!(out, "variant: not identified: {reason}");
    }
    notes(&mut out, &i.notes);
    (out, i.complete && i.variant_reason.is_none())
}

pub fn live(l: &Live) -> (String, bool) {
    let mut out = format!("source: {}\n", l.source.word());
    for r in &l.readings {
        let reason = r.reason.as_deref().unwrap_or("");
        let unit = r.control_unit.as_deref().unwrap_or_default();
        let _ = match (r.min, r.mean, r.max) {
            (Some(min), Some(mean), Some(max)) => writeln!(
                out,
                "{} [{unit}]: mean {mean} {} (min {min}, max {max}, count {})",
                r.name, r.unit, r.count
            ),
            _ if r.state == "unsupported" => writeln!(out, "{}: unsupported", r.name),
            _ => writeln!(out, "{}: ERROR {reason}", r.name),
        };
        if r.count > 0 && r.failed > 0 {
            let _ = writeln!(out, "  {} readings failed: {reason}", r.failed);
        }
    }
    notes(&mut out, &l.notes);
    let complete = l
        .readings
        .iter()
        .all(|r| r.state != "error" && r.failed == 0);
    (out, complete)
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
        let _ = write!(out, "{} {}", zone.zone, zone.name);
        if let Some(session) = zone.session {
            let _ = write!(out, " [{session}]");
        }
        out.push('\n');
        let reason = zone.reason.as_deref().unwrap_or("");
        if !zone.ok {
            let _ = writeln!(out, "  ERROR {reason}");
        } else if zone.masked {
            let _ = writeln!(out, "  {reason} (--show-identity shows it)");
        } else {
            let _ = writeln!(out, "  raw: {}", zone.raw.as_deref().unwrap_or(""));
            for field in &zone.fields {
                let _ = writeln!(out, "  {}: {}", field.name, shown(field));
            }
        }
    }
    notes(&mut out, &z.notes);
    (out, z.complete)
}

pub fn written(w: &Written) -> (String, bool) {
    let mut out = format!(
        "source: {}\nwritten: {}\ndefinitions: {}, chosen by {}\nzones saved: {}, failed: {}\n",
        w.source.word(),
        clean(&w.file.display().to_string()),
        clean(&w.definitions.file),
        w.definitions.chosen_by,
        w.saved,
        w.failed
    );
    for omitted in &w.omitted {
        let _ = writeln!(out, "omitted {}: {}", omitted.zone, omitted.reason);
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
                let _ = writeln!(out, "{} {name}", change.zone);
            }
            None => {
                let _ = writeln!(out, "{}", change.zone);
            }
        }
        if change.masked {
            out.push_str("  changed (hidden: identity data)\n");
            continue;
        }
        let raw = |side: &Option<String>| side.clone().unwrap_or_default();
        let _ = writeln!(
            out,
            "  raw: {} -> {}",
            raw(&change.before),
            raw(&change.after)
        );
        for field in &change.fields {
            let (before, after) = (shown(&field.before), shown(&field.after));
            let _ = writeln!(out, "  {}: {before} -> {after}", field.name);
        }
    }
    for skipped in &d.not_compared {
        let _ = writeln!(out, "{} NOT COMPARED: {}", skipped.zone, skipped.reason);
    }
    if !d.never_saved.is_empty() {
        let zones = d.never_saved.join(", ");
        let _ = writeln!(out, "never saved, so not compared (identity data): {zones}");
    }
    notes(&mut out, &d.notes);
    (out, d.not_compared.is_empty())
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
        let _ = writeln!(out, "\n{title}:");
        if checks.is_empty() {
            out.push_str("  nothing\n");
        }
        for check in checks {
            let _ = writeln!(out, "  {}: {}", check.what, clean(&check.detail));
        }
    }
    (out, true)
}
