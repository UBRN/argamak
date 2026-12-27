//! Zone definitions in the PyPSADiag JSON format. They say what the bytes of a zone mean. The files
//! are read at run time from the person's own copy; none are part of argamak.

mod field;
mod files;
mod identity;
#[cfg(test)]
mod tests;

pub use files::{load_definitions, zone_file};
pub use identity::{data_looks_like_identity, has_identity_word, is_identification};

use crate::common::{MAX_FILE_BYTES, ZoneId, clean, parse_zone_id};
use field::{Field, SharedChoices, read_shared};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The largest known zone file has 516 zones.
pub const MAX_ZONES: usize = 2000;

/// The largest known zone file has 839 fields.
const MAX_FIELDS: usize = 10_000;

/// An object's entries as written: a map would silently drop repeated keys.
struct Entries(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Entries {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Collect;
        impl<'de> serde::de::Visitor<'de> for Collect {
            type Value = Entries;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Entries, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Entries(entries))
            }
        }
        deserializer.deserialize_map(Collect)
    }
}

#[derive(Deserialize)]
struct Root {
    #[serde(default)]
    tx_id: String,
    #[serde(default)]
    rx_id: String,
    zones: Entries,
    /// A file of further zones, relative to the root of the checkout.
    include_zone_object: Option<String>,
    /// Lists of choices that several fields share, by name.
    #[serde(default)]
    enums: BTreeMap<String, Value>,
}

#[derive(Debug)]
pub struct ZoneFile {
    pub tx: String,
    pub rx: String,
    pub zones: BTreeMap<ZoneId, Zone>,
    pub include: Option<String>,
    shared: SharedChoices,
}

#[derive(Debug)]
pub struct Zone {
    pub name: String,
    fields: Vec<Field>,
    id: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Decoded {
    pub name: String,
    pub decoded: Option<Value>,
    pub reason: Option<String>,
}

pub fn parse_zone_file(text: &str) -> Result<ZoneFile, String> {
    let root: Root = parse(text)?;
    let mut file = ZoneFile {
        tx: clean(&root.tx_id),
        rx: clean(&root.rx_id),
        zones: BTreeMap::new(),
        include: root.include_zone_object,
        shared: read_shared(&root.enums),
    };
    file.zones = file.read_zones(&root.zones)?;
    Ok(file)
}

fn parse<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("the zone file is too large".into());
    }
    serde_json::from_str(text)
        .map_err(|e| format!("not a zone file (line {}, column {})", e.line(), e.column()))
}

impl ZoneFile {
    /// Adds the zones of the included file. As in the original application,
    /// they replace zones of the same id.
    pub fn add_included(&mut self, text: &str) -> Result<(), String> {
        let zones = self.read_zones(&parse(text)?)?;
        self.zones.extend(zones);
        if self.zones.len() > MAX_ZONES {
            return Err(format!("more than {MAX_ZONES} zones in one file"));
        }
        Ok(())
    }

    fn read_zones(&self, entries: &Entries) -> Result<BTreeMap<ZoneId, Zone>, String> {
        if entries.0.len() > MAX_ZONES {
            return Err(format!("more than {MAX_ZONES} zones in one file"));
        }
        let mut zones = BTreeMap::new();
        for (key, entry) in &entries.0 {
            if key.starts_with('_') {
                continue;
            }
            let bad = |what: &str| format!("zone entry {what}: {}", clean(key));
            let did = parse_zone_id(key).ok_or_else(|| bad("has no four digit hex id"))?;
            if !entry.is_object() {
                return Err(bad("is not an object"));
            }
            let id = clean(entry["id"].as_str().unwrap_or_default());
            let name = match entry["name"].as_str() {
                Some(name) => clean(name),
                None => id.clone(),
            };
            let mut fields = Vec::new();
            self.collect_fields(entry, &name, &mut fields);
            if zones.insert(did, Zone { name, fields, id }).is_some() {
                return Err(bad("appears twice"));
            }
        }
        if zones.values().map(|zone| zone.fields.len()).sum::<usize>() > MAX_FIELDS {
            return Err(format!("more than {MAX_FIELDS} fields in one file"));
        }
        Ok(zones)
    }

    /// A "multi" entry lists its fields in "params" or as nested objects.
    fn collect_fields(&self, entry: &Value, name: &str, out: &mut Vec<Field>) {
        if entry["form_type"] == "multi" {
            if let Some(list) = entry["params"].as_array() {
                for item in list {
                    let name = item["name"].as_str().unwrap_or(name);
                    self.collect_fields(item, name, out);
                }
            } else if let Some(map) = entry.as_object() {
                for (key, item) in map {
                    if item.get("form_type").is_some() || item.get("byte").is_some() {
                        let name = item["name"].as_str().unwrap_or(key);
                        self.collect_fields(item, name, out);
                    }
                }
            }
            return;
        }
        out.push(Field::read(entry, name, &self.shared));
    }
}

impl Zone {
    pub fn decode(&self, data: &[u8]) -> Vec<Decoded> {
        self.fields
            .iter()
            .map(|field| {
                let (decoded, reason) = match field.value(data) {
                    Ok(value) => (Some(value), None),
                    Err(reason) => (None, Some(reason)),
                };
                Decoded {
                    name: field.name.clone(),
                    decoded,
                    reason,
                }
            })
            .collect()
    }
}
