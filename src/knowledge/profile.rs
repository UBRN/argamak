//! A car family: its control units, how they are reached, and in which kinds they come.

use super::{CanId, Confirmed, Evidence, Origin, Setting, written};
use crate::common::ZoneId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// The brand and the family, as in the path of the file.
    pub id: String,
    pub name: String,
    /// "simulated", "unverified" or "verified".
    pub status: String,
    pub notes: String,
    /// Shown with every result from a serial port.
    pub serial_note: Option<String>,
    /// Said instead of the usual reasons when a real car does not answer
    /// standard OBD.
    pub obd_note: Option<String>,
    /// The name a diagnostic tool shows for the head unit that CarPlay could be put on. BMW and MINI
    /// only; under any other family the head unit check is not offered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carplay_unit: Option<String>,
    #[serde(default)]
    pub modules: Vec<Module>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub name: String,
    pub label: String,
    /// The address it is asked on, and the one it answers on.
    pub tx: CanId,
    pub rx: CanId,
    /// The unit's own address, sent as the first data byte of every frame, where many units share
    /// one request identifier (BMW and MINI). Its replies then begin with the tester's byte F1.
    #[serde(
        default,
        with = "written::maybe_byte",
        skip_serializing_if = "Option::is_none"
    )]
    pub address: Option<u8>,
    pub pins: Option<String>,
    /// The definitions of a module that comes in one kind only.
    pub zone_file: Option<String>,
    /// The data identifiers that `identify` reads; no others.
    #[serde(default, with = "written::zones")]
    pub identify: Vec<ZoneId>,
    /// Whether fault codes may be read from the module.
    #[serde(default)]
    pub codes: bool,
    /// Brakes, stability, airbag, steering, driver assistance: a refusal stands, and no extended session
    /// is asked for. There is no default: whoever adds a module has to decide.
    pub safety: bool,
    /// Zones that hold the vehicle identity or a serial number.
    #[serde(default, with = "written::zones")]
    pub identity: Vec<ZoneId>,
    /// Zones that change by themselves, such as a clock or a counter.
    #[serde(default, with = "written::zones")]
    pub live: Vec<ZoneId>,
    pub evidence: Evidence,
    pub origin: Origin,
    pub sources: Vec<String>,
    pub confirmed: Option<Confirmed>,
    /// The kinds of a module that comes in several.
    #[serde(default)]
    pub variants: Vec<Variant>,
}

/// One kind of a module, and how the module shows that it is this one.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    pub zone_file: String,
    /// Part numbers: bytes 1 to 5 of identifier F080, ten digits each.
    #[serde(default, with = "written::byte_lists")]
    pub parts: Vec<Vec<u8>>,
    /// For kinds told apart by maker and software instead: bytes 6 and 7 of
    /// F080, four hex digits.
    #[serde(default, with = "written::byte_lists")]
    pub supplier: Vec<Vec<u8>>,
    /// Bytes 19 to 22 of F080, eight hex digits each.
    #[serde(default, with = "written::byte_lists")]
    pub software: Vec<Vec<u8>>,
    /// The number from which this kind works out the answer that unlocks it. Without one, nothing
    /// of it can be changed.
    #[serde(
        default,
        deserialize_with = "written::key::deserialize",
        skip_serializing
    )]
    pub coding_key: Option<u16>,
    pub evidence: Evidence,
    pub origin: Origin,
    pub sources: Vec<String>,
    pub confirmed: Option<Confirmed>,
    /// What may be changed in this kind.
    #[serde(default)]
    pub settings: Vec<Setting>,
}

/// Bytes at a fixed place of identifier F080, of which one of `any_of` has to be there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantMark<'a> {
    pub first: usize,
    pub any_of: &'a [Vec<u8>],
}

impl Variant {
    /// What shows this kind. All of them have to be there.
    pub fn marks(&self) -> Vec<VariantMark<'_>> {
        let marks = [(0, &self.parts), (5, &self.supplier), (18, &self.software)];
        marks
            .into_iter()
            .filter(|(_, any_of)| !any_of.is_empty())
            .map(|(first, any_of)| VariantMark { first, any_of })
            .collect()
    }

    fn shown_by(&self, data: &[u8]) -> bool {
        let marks = self.marks();
        let there = |mark: &VariantMark| {
            let rest = data.get(mark.first..).unwrap_or_default();
            mark.any_of.iter().any(|wanted| rest.starts_with(wanted))
        };
        !marks.is_empty() && marks.iter().all(there)
    }
}

/// The identifier that tells the variants apart.
pub const VARIANT_IDENTIFIER: ZoneId = 0xF080;

/// The identifier that tells two units of one kind apart (ISO 14229).
pub const SERIAL_NUMBER: ZoneId = 0xF18C;

impl Module {
    pub fn marks_identity(&self, zone: ZoneId) -> bool {
        self.identity.contains(&zone)
    }

    /// The variant that the data of identifier F080 shows, if it shows one.
    pub fn variant_of(&self, data: &[u8]) -> Option<&Variant> {
        self.variants.iter().find(|v| v.shown_by(data))
    }

    pub fn has_variant(&self, name: &str) -> bool {
        self.variants
            .iter()
            .any(|v| v.name.eq_ignore_ascii_case(name))
    }

    pub fn variant_names(&self) -> String {
        let names: Vec<&str> = self.variants.iter().map(|v| v.name.as_str()).collect();
        names.join(", ")
    }
}

impl Profile {
    /// What to say next to values decoded under a profile nobody has confirmed.
    pub fn unverified_note(&self) -> Option<String> {
        (self.status != "verified").then(|| {
            format!(
                "profile {} is {}: its decoded values have not been confirmed on a car by \
                 this project; check them against the car",
                self.id, self.status
            )
        })
    }

    pub fn module(&self, name: &str) -> Result<&Module, String> {
        let found = self
            .modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(name));
        found.ok_or_else(|| {
            let names: Vec<&str> = self.modules.iter().map(|m| m.name.as_str()).collect();
            if names.is_empty() {
                format!(
                    "profile {} has no modules; name a car family with --profile (`argamak \
                     profiles` lists them)",
                    self.id
                )
            } else {
                format!(
                    "unknown module; profile {} has: {}",
                    self.id,
                    names.join(", ")
                )
            }
        })
    }
}
