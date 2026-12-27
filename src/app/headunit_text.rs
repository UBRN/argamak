//! The result of the head unit check as text for a terminal.

use super::text::notes;
use crate::read::headunit::{HeadUnit, Outcome, Verdict};

/// The result, and whether it came to one.
pub fn head_unit(unit: &HeadUnit) -> (String, bool) {
    let (word, meaning) = match unit.verdict {
        Verdict::NotPossible => ("not_possible", "something that is required is not there"),
        Verdict::Unknown => ("unknown", "something that is required is not known"),
        Verdict::NoObstacleFound => (
            "no_obstacle_found",
            "nothing that was checked stands against CarPlay on this head unit. That is no proof \
             that it will run: nothing was tried on a head unit, and argamak has no CarPlay yet",
        ),
    };
    let mut out = format!(
        "source: {}\nprofile: {}\nresult: {word}\n{meaning}\n\nrequired:\n",
        unit.source, unit.profile
    );
    let with = |value: &Option<String>| match value {
        Some(value) => format!(" {value}"),
        None => String::new(),
    };
    for check in &unit.checks {
        let result = match check.result {
            Outcome::Ok => "ok",
            Outcome::Obstacle => "OBSTACLE",
            Outcome::Unknown => "UNKNOWN",
        };
        let value = with(&check.value);
        say!(out, "  {}: {result}{value} ({})", check.name, check.reason);
    }
    out.push_str("information:\n");
    for one in &unit.information {
        say!(out, "  {}:{} ({})", one.name, with(&one.value), one.note);
    }
    out.push_str("not checked:\n");
    for one in unit.not_checked {
        say!(out, "  {one}");
    }
    notes(&mut out, &unit.notes);
    (out, unit.verdict != Verdict::Unknown)
}
