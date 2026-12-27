//! Car families. The data is in `profiles/*.toml` and is built into the binary.

use serde::{Deserialize, Serialize};

const FILES: [&str; 3] = [
    include_str!("../profiles/generic-obd.toml"),
    include_str!("../profiles/psa-aee2010.toml"),
    include_str!("../profiles/volvo-spa.toml"),
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// "simulated", "unverified" or "verified".
    pub status: String,
    pub notes: String,
    /// Shown with every result from a serial port.
    pub serial_note: Option<String>,
    #[serde(default)]
    pub modules: Vec<Module>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub name: String,
    pub label: String,
    pub tx: String,
    pub rx: String,
    pub pins: Option<String>,
    /// The definitions of a module that comes in one kind only.
    pub zone_file: Option<String>,
    /// The data identifiers that `identify` reads; no others.
    #[serde(default)]
    pub identify: Vec<String>,
    /// Whether fault codes may be read from the module.
    #[serde(default)]
    pub codes: bool,
    /// Where the address comes from.
    pub sources: Vec<String>,
    /// The kinds of a module that comes in several.
    #[serde(default)]
    pub variants: Vec<Variant>,
    #[serde(default)]
    pub fields: Vec<Mark>,
}

/// One kind of a module, and how the module shows that it is this one.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    pub zone_file: String,
    /// Bytes 6 and 7 of identifier F080, four hex digits.
    pub supplier: String,
    /// Bytes 19 to 22 of identifier F080, eight hex digits each.
    pub software: Vec<String>,
    pub source: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub zone: String,
    #[serde(default)]
    pub identity: bool,
}

/// The identifier that tells the variants apart.
pub const VARIANT_IDENTIFIER: u16 = 0xF080;

impl Module {
    pub fn marks_identity(&self, did: u16) -> bool {
        self.fields
            .iter()
            .any(|mark| mark.identity && crate::zones::parse_zone_id(&mark.zone) == Some(did))
    }

    /// The variant that the data of identifier F080 shows, if it shows one.
    pub fn variant_of(&self, data: &[u8]) -> Option<&Variant> {
        let hex = |from: usize, to: usize| -> Option<String> {
            let bytes = data.get(from..to)?;
            Some(bytes.iter().map(|b| format!("{b:02X}")).collect())
        };
        let (supplier, software) = (hex(5, 7)?, hex(18, 22)?);
        self.variants
            .iter()
            .find(|v| v.supplier == supplier && v.software.contains(&software))
    }

    pub fn variant_names(&self) -> String {
        let names: Vec<&str> = self.variants.iter().map(|v| v.name.as_str()).collect();
        names.join(", ")
    }
}

impl Profile {
    pub fn module(&self, name: &str) -> Result<&Module, String> {
        let found = self
            .modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(name));
        found.ok_or_else(|| {
            let names: Vec<&str> = self.modules.iter().map(|m| m.name.as_str()).collect();
            if names.is_empty() {
                format!("profile {} has no modules", self.id)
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

pub fn all() -> Vec<Profile> {
    FILES
        .iter()
        .map(|text| toml::from_str(text).expect("a built-in profile is valid"))
        .collect()
}

pub fn load(id: &str) -> Result<Profile, String> {
    let profiles = all();
    let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
    let unknown = format!("unknown profile; choose one of: {}", ids.join(", "));
    profiles.into_iter().find(|p| p.id == id).ok_or(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::CanId;

    #[test]
    fn built_in_profiles_are_complete() {
        for profile in all() {
            assert!(["simulated", "unverified", "verified"].contains(&profile.status.as_str()));
            for module in &profile.modules {
                let (tx, rx) = (CanId::parse(&module.tx), CanId::parse(&module.rx));
                let (tx, rx) = (tx.expect(&module.tx), rx.expect(&module.rx));
                assert_eq!(tx.is_extended(), rx.is_extended());
                assert!(module.sources.iter().all(|s| s.starts_with("https://")));
                assert!(!module.sources.is_empty());
                for did in &module.identify {
                    let did = crate::zones::parse_zone_id(did).expect(did);
                    // identification identifiers only
                    assert!((0xF080..=0xF1FF).contains(&did), "{did:04X}");
                }
                // A module with zones to read has its identity zones marked.
                if module.zone_file.is_some() || !module.variants.is_empty() {
                    assert!(module.marks_identity(0xF190) && module.marks_identity(0xF18C));
                }
                assert!(module.zone_file.is_none() || module.variants.is_empty());
            }
        }
        // Where two sources were required, two are named.
        for (profile, name) in [
            ("psa-aee2010", "abs"),
            ("psa-aee2010", "airbag"),
            ("psa-aee2010", "steering"),
            ("volvo-spa", "cem"),
            ("volvo-spa", "ecm"),
            ("volvo-spa", "tcm"),
        ] {
            let profile = load(profile).unwrap();
            let module = profile.module(name).unwrap();
            assert!(
                module.sources.len() >= 2 && module.zone_file.is_none(),
                "{name}"
            );
        }
        for module in load("volvo-spa").unwrap().modules {
            assert!(!module.codes, "identification only: {}", module.name);
        }
        assert!(load("psa-aee2010").unwrap().module("BSI").is_ok());
        assert!(load("generic-obd").unwrap().module("bsi").is_err());
    }
}
