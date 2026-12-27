//! One setting of a control unit that may be changed, and where its bits are.

use super::{Confirmed, Evidence, Origin, written};
use crate::common::ZoneId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    #[serde(with = "written::zone")]
    pub zone: ZoneId,
    /// What a person types.
    pub name: String,
    /// What it is in the car.
    pub label: String,
    /// Bytes in the whole zone. A unit whose zone has another length is another version.
    pub length: usize,
    /// The first byte of the setting, counted from 0.
    #[serde(default)]
    pub byte: usize,
    /// How many bytes the mask covers.
    #[serde(default = "one")]
    pub width: usize,
    /// The bits of this setting, where they stand.
    #[serde(with = "written::bits")]
    pub mask: u64,
    pub choices: Vec<Choice>,
    pub evidence: Evidence,
    pub origin: Origin,
    pub sources: Vec<String>,
    pub confirmed: Option<Confirmed>,
}

fn one() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub name: String,
    /// Already where the mask is, not shifted.
    #[serde(rename = "value", with = "written::bits")]
    pub bits: u64,
}

/// The bits of a setting, without where the knowledge comes from. Big endian over `width` bytes
/// from `first`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub zone: ZoneId,
    pub name: String,
    /// Exact length this layout is valid for.
    pub zone_length: usize,
    pub first: usize,
    /// 1 to 8 bytes.
    pub width: usize,
    /// Bits of this field, not shifted. Never zero.
    pub mask: u64,
    pub choices: Vec<Choice>,
}

impl Setting {
    pub fn field(&self) -> Field {
        Field {
            zone: self.zone,
            name: self.name.clone(),
            zone_length: self.length,
            first: self.byte,
            width: self.width,
            mask: self.mask,
            choices: self.choices.clone(),
        }
    }

    pub fn choice_names(&self) -> String {
        let names: Vec<&str> = self.choices.iter().map(|c| c.name.as_str()).collect();
        names.join(", ")
    }
}
