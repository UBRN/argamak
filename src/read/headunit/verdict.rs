//! What a report says about a head unit: which of the required things are there, and the result.
//! What is not known is never taken for "not there".

use super::forms::{self, version};
use super::report::{Report, Status};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Something that is required is not there.
    NotPossible,
    /// Nothing speaks against it, but something that is required is not known.
    Unknown,
    /// Every required thing is there. This is no promise: much is not looked at.
    NoObstacleFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    Obstacle,
    Unknown,
}

/// One required thing.
#[derive(Serialize)]
pub struct Finding {
    pub name: &'static str,
    pub result: Outcome,
    pub value: Option<String>,
    pub reason: String,
}

/// One thing that is told and decides nothing.
#[derive(Serialize)]
pub struct Information {
    pub name: &'static str,
    pub value: Option<String>,
    pub note: String,
}

#[derive(Serialize)]
pub struct HeadUnit {
    /// Always "file": nothing shows that a file comes from a car.
    pub source: &'static str,
    pub profile: String,
    pub verdict: Verdict,
    pub checks: Vec<Finding>,
    pub information: Vec<Information>,
    pub not_checked: [&'static str; 5],
    pub notes: Vec<String>,
}

const NOT_CHECKED: [&str; 5] = [
    "whether the authentication chip answers",
    "where the gear can be read, which the reversing camera depends on",
    "root access to the unit",
    "how sound can reach the speakers",
    "whether the software version of the unit fits",
];

/// Collects the values that may be shown, and the names of those that may not.
#[derive(Default)]
struct Shown {
    hidden: Vec<&'static str>,
}

impl Shown {
    /// The value in the form that `form` allows. One that does not have it is not shown, and that is
    /// said.
    fn value(
        &mut self,
        name: &'static str,
        value: Option<&str>,
        form: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let value = value.filter(|value| !value.is_empty())?;
        let allowed = form(value);
        if allowed.is_none() {
            self.hidden.push(name);
        }
        allowed.filter(|shown| !shown.is_empty())
    }
}

/// Why a key has no value.
fn not_read(report: &Report, key: &str) -> &'static str {
    match report.status(key) {
        Some(Status::Absent) => "the unit has nothing to read it from",
        Some(Status::Failed) => "it could not be read on the unit",
        Some(Status::Ok) => "the report has no value",
        None => "it is not in the report",
    }
}

fn unit_name(wanted: &str, given: Option<&str>, shown: &mut Shown) -> Finding {
    let given = given.map(str::trim).filter(|name| !name.is_empty());
    let (result, reason) = match given {
        None => (
            Outcome::Unknown,
            format!(
                "not given: a diagnostic tool for BMW and MINI shows the name of the head unit in \
                 its list of control units; name it with --unit ({wanted} can be checked)"
            ),
        ),
        Some(name) if name.eq_ignore_ascii_case(wanted) => {
            (Outcome::Ok, "the head unit that is checked for".into())
        }
        Some(_) => (
            Outcome::Obstacle,
            format!("another head unit: only {wanted} can be checked for"),
        ),
    };
    Finding {
        name: "unit",
        result,
        value: shown.value("unit", given, |name| forms::unit(name, wanted)),
        reason,
    }
}

/// A required value: `judged` gives `None` when the value says neither yes nor no.
fn by_value(
    report: &Report,
    name: &'static str,
    shown: &mut Shown,
    needs: &str,
    form: impl Fn(&str) -> Option<String>,
    judged: impl Fn(&str) -> Option<bool>,
) -> Finding {
    let value = report.value(name);
    let (result, reason) = match value.and_then(&judged) {
        Some(true) => (Outcome::Ok, format!("{needs} is needed")),
        Some(false) => (
            Outcome::Obstacle,
            format!("{needs} is needed, and this is not"),
        ),
        None => match value {
            Some(value) if !value.is_empty() => (
                Outcome::Unknown,
                format!("{needs} is needed, and the value cannot be understood"),
            ),
            _ => (Outcome::Unknown, not_read(report, name).to_owned()),
        },
    };
    Finding {
        name,
        result,
        value: shown.value(name, value, form),
        reason,
    }
}

/// Whether something is there, for a key that says only that. A value with it says that the report
/// is not what the text on the unit printed, so nothing is known.
fn there(report: &Report, name: &str) -> Option<bool> {
    match report.status(name) {
        Some(Status::Ok) if report.value_is_empty(name) => Some(true),
        Some(Status::Absent) => Some(false),
        _ => None,
    }
}

/// A required thing that only has to be there.
fn by_presence(report: &Report, name: &'static str, what: &str) -> Finding {
    let (result, reason) = match there(report, name) {
        Some(true) => (Outcome::Ok, format!("{what} is there")),
        Some(false) => (Outcome::Obstacle, format!("{what} is not there")),
        None if report.status(name) == Some(Status::Ok) => (
            Outcome::Unknown,
            "the report has a value where none belongs".into(),
        ),
        None => (Outcome::Unknown, not_read(report, name).to_owned()),
    };
    Finding {
        name,
        result,
        value: None,
        reason,
    }
}

/// The phone is reached over a network: with the driver for it, or through a network device of the
/// program's own. One of the two is enough.
fn network(report: &Report) -> Finding {
    let (ncm, tun) = (there(report, "ncm"), there(report, "tun"));
    let (result, reason) = if ncm == Some(true) {
        (Outcome::Ok, "the kernel has the USB network driver (NCM)")
    } else if tun == Some(true) {
        (Outcome::Ok, "a network device can be made (/dev/net/tun)")
    } else if ncm == Some(false) && tun == Some(false) {
        (
            Outcome::Obstacle,
            "neither the USB network driver (NCM) nor /dev/net/tun is there",
        )
    } else {
        (
            Outcome::Unknown,
            "neither the USB network driver (NCM) nor /dev/net/tun is known to be there",
        )
    };
    Finding {
        name: "network",
        result,
        value: None,
        reason: reason.into(),
    }
}

fn information(report: &Report, shown: &mut Shown) -> Vec<Information> {
    let mut all = Vec::new();
    let mut tell = |name, value, note: &str| {
        all.push(Information {
            name,
            value,
            note: note.into(),
        });
    };

    let libc = report.value("libc");
    let note = match libc.and_then(version) {
        Some(found) if found < (2, 17) => {
            "older than glibc 2.17: a static program and a bridge for the maker's libraries are needed"
        }
        Some(_) => "glibc 2.17 or newer",
        None => "the version of the C library is not known",
    };
    tell("libc", shown.value("libc", libc, forms::library), note);

    let software = shown.value("software", report.value("software"), forms::software);
    let note = match report.value("software") {
        Some(_) => "the first line of /etc/version",
        None => "the software version is not known",
    };
    tell("software", software, note);

    let note = match there(report, "wifi") {
        Some(true) => "the unit has a Wi-Fi interface",
        Some(false) => "no Wi-Fi interface: by cable only",
        _ => "whether the unit has Wi-Fi is not known",
    };
    tell("wifi", None, note);

    let note = match there(report, "apple_rule") {
        Some(true) => "the unit has the USB rule that switches an Apple device back",
        Some(false) => "the file of the USB rule that is known for this is not there",
        _ => "whether a USB rule switches an Apple device back is not known",
    };
    tell("apple_rule", None, note);

    let mode = report.value("root_mode");
    let note = match mode {
        Some("ro") => "the root file system is read only",
        Some("rw") => "the root file system can be written",
        _ => "whether the root file system can be written is not known",
    };
    tell(
        "root_mode",
        shown.value("root_mode", mode, forms::root_mode),
        note,
    );

    for (name, place) in [
        ("free_system_kb", "KB free on the root file system"),
        ("free_data_kb", "KB free on the file system of /var"),
    ] {
        let amount = shown.value(name, report.value(name), forms::amount);
        let note = match amount {
            Some(_) => place.to_owned(),
            None => format!("not known: {place}"),
        };
        tell(name, amount, &note);
    }
    all
}

pub(super) fn judge(profile: &str, wanted: &str, unit: Option<&str>, report: &Report) -> HeadUnit {
    let mut shown = Shown::default();
    let checks = vec![
        unit_name(wanted, unit, &mut shown),
        by_value(
            report,
            "machine",
            &mut shown,
            "an armv7l processor",
            forms::processor,
            |v| forms::processor(v).map(|name| name == "armv7l"),
        ),
        by_value(
            report,
            "cpu_features",
            &mut shown,
            "VFPv3 or VFPv4",
            forms::features,
            forms::has_wanted_feature,
        ),
        by_value(
            report,
            "kernel",
            &mut shown,
            "Linux 3.2 or newer",
            forms::kernel,
            |v| version(v).map(|found| found >= (3, 2)),
        ),
        by_presence(report, "usb", "the folder of USB devices"),
        by_presence(report, "i2c0", "/dev/i2c-0, where the chip is expected,"),
        network(report),
    ];
    let information = information(report, &mut shown);

    let has = |wanted| checks.iter().any(|check| check.result == wanted);
    let verdict = if has(Outcome::Obstacle) {
        Verdict::NotPossible
    } else if has(Outcome::Unknown) || report.cut_off {
        Verdict::Unknown
    } else {
        Verdict::NoObstacleFound
    };

    let mut notes = Vec::new();
    if report.cut_off {
        notes.push(
            "the report is cut off: its last line is missing or does not count what is there. \
             Collect it again"
                .into(),
        );
    }
    if let Some(line) = report.first_unknown_line {
        notes.push(format!(
            "keys that this argamak does not know were ignored: {}, the first on line {line}",
            report.unknown_keys
        ));
    }
    if !shown.hidden.is_empty() {
        notes.push(format!(
            "hidden, because it does not have the form that is expected (it could be a number that \
             says whose this is): {}",
            shown.hidden.join(", ")
        ));
    }

    HeadUnit {
        source: "file",
        profile: profile.to_owned(),
        verdict,
        checks,
        information,
        not_checked: NOT_CHECKED,
        notes,
    }
}
