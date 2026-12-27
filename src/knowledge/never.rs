//! The zones that are never changed. The list is a file of its own, so that a mistake in a car's
//! file is caught by something that was written apart from it.

use super::{Confirmed, Evidence, Origin, written};
use crate::common::ZoneId;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

const FILE: &str = include_str!("../../knowledge/never-changed.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    never: Vec<Never>,
}

/// One zone, or all from `zone` to `to`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Never {
    pub profile: String,
    pub module: String,
    #[serde(with = "written::zone")]
    pub zone: ZoneId,
    #[serde(default, with = "written::maybe_zone")]
    pub to: Option<ZoneId>,
    pub why: String,
    pub evidence: Evidence,
    pub origin: Origin,
    pub sources: Vec<String>,
    pub confirmed: Option<Confirmed>,
}

impl Never {
    pub fn zones(&self) -> RangeInclusive<ZoneId> {
        self.zone..=self.to.unwrap_or(self.zone)
    }

    pub fn is_for(&self, profile: &str, module: &str) -> bool {
        self.profile == profile && self.module == module
    }
}

pub fn never_changed() -> Result<Vec<Never>, String> {
    parse(FILE)
        .map_err(|e| format!("the built-in file knowledge/never-changed.toml is not valid: {e}"))
}

pub(super) fn parse(text: &str) -> Result<Vec<Never>, toml::de::Error> {
    toml::from_str(text).map(|list: List| list.never)
}
