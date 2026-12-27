//! Zone definitions in the PyPSADiag JSON format, and decoding of zone data.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Limits for files that come from outside. The largest known zone file has
/// about 200 KB and 516 zones.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_ZONES: usize = 2000;

/// Escapes characters that could forge or hide text on a terminal.
pub fn clean(text: &str) -> String {
    let unsafe_char =
        |c: char| c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    text.chars()
        .map(|c| match unsafe_char(c) {
            true => c.escape_unicode().to_string(),
            false => c.to_string(),
        })
        .collect()
}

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
    pub zones: BTreeMap<u16, Zone>,
    pub include: Option<String>,
    enums: BTreeMap<String, Value>,
}

#[derive(Debug)]
pub struct Zone {
    pub name: String,
    pub fields: Vec<Field>,
    id: String,
}

/// The keys of a field that are understood or that only concern display and
/// editing. Any other key may change what the bytes mean.
const FIELD_KEYS: [&str; 27] = [
    "_comment",
    "alt_name",
    "available_logic",
    "byte",
    "byte_range",
    "cfg_name_p",
    "cfg_tooltip",
    "comment",
    "decimals",
    "extra_name",
    "form_type",
    "id",
    "mask",
    "max",
    "min",
    "name",
    "name_original",
    "offset",
    "padding_byte",
    "params",
    "params_ref",
    "read_only",
    "scale",
    "signed",
    "tab",
    "type",
    "zoneLength",
];

/// One value inside a zone.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Field {
    pub name: String,
    extra_name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    form_type: Option<String>,
    byte: Option<usize>,
    mask: Option<String>,
    params: Option<Vec<Choice>>,
    params_ref: Option<String>,
    available_logic: Option<String>,
    #[serde(rename = "zoneLength")]
    zone_length: Option<Lengths>,
    byte_range: Option<usize>,
    padding_byte: Option<String>,
    scale: Option<f64>,
    offset: Option<f64>,
    decimals: Option<usize>,
    signed: bool,
    /// Why the definition as a whole cannot be used.
    #[serde(skip)]
    problem: Option<String>,
}

/// The zone length a field was written for; some files list several.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Lengths {
    One(usize),
    Any(Vec<usize>),
}

impl Lengths {
    fn include(&self, length: usize) -> bool {
        match self {
            Lengths::One(one) => *one == length,
            Lengths::Any(any) => any.contains(&length),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Choice {
    name: String,
    value: Option<String>,
    mask: Option<String>,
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
        enums: root.enums,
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

    fn read_zones(&self, entries: &Entries) -> Result<BTreeMap<u16, Zone>, String> {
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
        let mut field = Field::deserialize(entry).unwrap_or_else(|_| Field {
            // An unreadable definition stays in the list and decodes to nothing.
            problem: Some("the definition is not understood".into()),
            ..Field::default()
        });
        let keys = entry.as_object().into_iter().flatten();
        if let Some((key, _)) = keys
            .into_iter()
            .find(|(key, _)| !FIELD_KEYS.contains(&key.as_str()))
        {
            field.problem = Some(format!("unknown key \"{}\" in the definition", clean(key)));
        }
        if field.params.is_none()
            && let Some(wanted) = &field.params_ref
        {
            let shared = self.enums.get(wanted);
            field.params = shared.and_then(|list| Vec::deserialize(list).ok());
            if field.params.is_none() {
                field.problem = Some("the shared list of choices is missing".into());
            }
        }
        field.name = clean(name);
        out.push(field);
    }
}

/// A zone id from a client or a file: exactly four hex digits.
pub fn parse_zone_id(text: &str) -> Option<u16> {
    if text.len() != 4 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(text, 16).ok()
}

fn mask_value(mask: &str) -> Option<u128> {
    u128::from_str_radix(mask, 2).ok()
}

/// The bytes as one number; at most 16 of them.
fn number(bytes: &[u8]) -> u128 {
    bytes.iter().fold(0, |all, b| all << 8 | u128::from(*b))
}

const TOO_SHORT: &str = "the zone data is too short for this field";

impl Field {
    fn value(&self, data: &[u8]) -> Result<Value, String> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        // A field written for one layout means nothing in another.
        if self
            .zone_length
            .as_ref()
            .is_some_and(|l| !l.include(data.len()))
        {
            return Err("the definition is for a zone of another length".into());
        }
        let numeric =
            self.scale.is_some() || self.offset.is_some() || self.decimals.is_some() || self.signed;
        let ranged = self.byte_range.is_some() || self.padding_byte.is_some();
        let kind = self.kind.as_deref();
        match self.form_type.as_deref().unwrap_or_default() {
            "checkbox" | "combobox" if numeric || ranged => {
                Err("a choice cannot be scaled, signed or ranged".into())
            }
            "checkbox" if matches!(kind, None | Some("bool" | "raw")) => self.checkbox(data),
            "combobox" if matches!(kind, None | Some("bool" | "hex" | "raw")) => {
                self.combobox(data)
            }
            "string" => match (&self.mask, self.byte_range) {
                (Some(_), None) if !ranged => self.masked_number(data),
                (None, Some(length)) if !numeric => self.range(data, length),
                (None, None) if !numeric && !ranged => self.whole(data),
                _ => Err("this combination of keys is not understood".into()),
            },
            _ => Err("this kind of field is not understood".into()),
        }
    }

    /// The data from the field's first byte on.
    fn rest<'a>(&self, data: &'a [u8]) -> Result<&'a [u8], String> {
        let rest = data.get(self.byte.unwrap_or(0)..);
        rest.filter(|rest| !rest.is_empty())
            .ok_or_else(|| TOO_SHORT.into())
    }

    /// The mask, and the bytes it covers. As in the original application the
    /// number of bytes follows from the highest bit of the mask.
    fn masked<'a>(&self, data: &'a [u8]) -> Result<(u128, &'a [u8]), String> {
        let mask = self.mask.as_deref().and_then(mask_value);
        let mask = mask.filter(|mask| *mask != 0);
        let mask = mask.ok_or("the mask is not understood")?;
        let width = (128 - mask.leading_zeros()).div_ceil(8) as usize;
        let bytes = self.rest(data)?.get(..width);
        Ok((mask, bytes.ok_or(TOO_SHORT)?))
    }

    fn checkbox(&self, data: &[u8]) -> Result<Value, String> {
        let active_low = match self.available_logic.as_deref() {
            Some("active_low") => true,
            Some("active_high") => false,
            None if self.mask.is_none() => false,
            // The original application reads a mask without it as active low.
            // Nothing says that this is meant, so it is not guessed.
            _ => return Err("the active level is not defined".into()),
        };
        let set = if self.mask.is_some() {
            let (mask, bytes) = self.masked(data)?;
            if mask.count_ones() != 1 || bytes.len() != 1 {
                return Err("a checkbox mask must select one bit of one byte".into());
            }
            number(bytes) & mask != 0
        } else {
            // Without a mask the whole zone is one 00 or 01 byte.
            match (self.byte.unwrap_or(0), data) {
                (0, [0]) => false,
                (0, [1]) => true,
                _ => return Err("the zone is not a single 00 or 01 byte".into()),
            }
        };
        Ok(Value::from(set != active_low))
    }

    fn combobox(&self, data: &[u8]) -> Result<Value, String> {
        if self.mask.is_none() {
            return Err("a choice without a mask is not understood".into());
        }
        let (mask, bytes) = self.masked(data)?;
        // Compared where it stands, not shifted, as in the original.
        let current = number(bytes) & mask;
        let choices: Vec<(u128, &str)> = self
            .params
            .iter()
            .flatten()
            .filter_map(|choice| {
                let wanted = match (&choice.value, &choice.mask) {
                    (Some(value), None) => u128::from_str_radix(value, 16).ok(),
                    (None, Some(bits)) => mask_value(bits),
                    _ => None,
                };
                wanted.map(|wanted| (wanted, choice.name.as_str()))
            })
            .collect();
        // Some lists count from the field's lowest bit although they are
        // compared in place: a value would then be read as another one.
        let shift = mask.trailing_zeros();
        if shift > 0
            && current != 0
            && choices.iter().all(|(wanted, _)| *wanted <= mask >> shift)
            && choices.iter().any(|(wanted, _)| *wanted & !mask != 0)
        {
            return Err("the choices seem to be numbered from the field's lowest bit".into());
        }
        let mut found: Vec<&str> = Vec::new();
        for &(wanted, name) in &choices {
            if wanted == current && !found.contains(&name) {
                found.push(name);
            }
        }
        match found[..] {
            [name] => Ok(Value::from(clean(name))),
            [] => Err(format!("value 0x{current:X} matches no choice")),
            _ => Err(format!("value 0x{current:X} matches several choices")),
        }
    }

    /// A number cut out by a mask: shifted down, then signed, scaled or, for a
    /// mileage, divided by ten.
    fn masked_number(&self, data: &[u8]) -> Result<Value, String> {
        let kind = self.kind.as_deref();
        if !matches!(
            kind,
            None | Some("raw" | "hex" | "int" | "string" | "mileage")
        ) {
            return Err("this kind of number is not understood".into());
        }
        let (mask, bytes) = self.masked(data)?;
        let code = (number(bytes) & mask) >> mask.trailing_zeros();
        let too_long = |_| "the number is too long";
        let mut code = i64::try_from(code).map_err(too_long)?;
        if self.signed {
            let field = mask >> mask.trailing_zeros();
            let bits = field.count_ones();
            if field & (field + 1) != 0 || bits > 32 {
                return Err("a signed number needs up to 32 bits side by side".into());
            }
            if code >= 1 << (bits - 1) {
                code -= 1 << bits;
            }
        }
        let mileage = kind == Some("mileage");
        match self.scale {
            Some(scale) => {
                if scale == 0.0 || mileage || self.decimals.is_some_and(|d| d > 10) {
                    return Err("the scale cannot be applied".into());
                }
                let value = self.offset.unwrap_or(0.0) + code as f64 * scale;
                let value = match self.decimals {
                    Some(places) => format!("{value:.places$}").parse().unwrap_or(value),
                    None => value,
                };
                Ok(Value::from(value))
            }
            None if self.offset.is_some() || self.decimals.is_some() => {
                Err("an offset or decimals without a scale".into())
            }
            None if mileage => Ok(Value::from(code as f64 / 10.0)),
            None => Ok(Value::from(code)),
        }
    }

    /// A slice of the zone: hex, text or a date.
    fn range(&self, data: &[u8], length: usize) -> Result<Value, String> {
        let bytes = self.rest(data)?.get(..length);
        let bytes = bytes.filter(|b| !b.is_empty()).ok_or(TOO_SHORT)?;
        let hex = || -> String { bytes.iter().map(|b| format!("{b:02X}")).collect() };
        match self.kind.as_deref() {
            // Supplier, system and tool codes are shown as they are: the
            // tables that name them stay with the definitions.
            None | Some("raw" | "zi_sup" | "zi_sys" | "zi_tool") => Ok(Value::from(hex())),
            Some("zi_cal") => Ok(Value::from(format!("96{}80", hex()))),
            Some("string_ascii") => {
                let padding = match &self.padding_byte {
                    Some(text) => Some(
                        u8::from_str_radix(text, 16)
                            .map_err(|_| "the padding is not understood")?,
                    ),
                    None => None,
                };
                ascii(bytes, padding)
            }
            Some("string_date") => date(bytes),
            Some(_) => Err("this kind of byte range is not understood".into()),
        }
    }

    /// A field without mask or byte range is the zone from its first byte on.
    fn whole(&self, data: &[u8]) -> Result<Value, String> {
        if self.byte.unwrap_or(0) != 0 {
            return Err("the definition does not say how long the field is".into());
        }
        let bytes = self.rest(data)?;
        let short = || match bytes.len() <= 4 {
            true => Ok(number(bytes) as u64),
            false => Err("the number is too long".to_owned()),
        };
        match self.kind.as_deref() {
            Some("string_ascii") => ascii(bytes, None),
            Some("string_date") => date(bytes),
            Some("int") => short().map(Value::from),
            Some("mileage") => short().map(|n| Value::from(n as f64 / 10.0)),
            _ => Err("raw data".into()),
        }
    }

    fn is_choice(&self) -> bool {
        matches!(self.form_type.as_deref(), Some("checkbox" | "combobox"))
    }
}

fn ascii(bytes: &[u8], padding: Option<u8>) -> Result<Value, String> {
    let end = bytes
        .iter()
        .rposition(|b| !matches!(b, 0x00 | 0xFF | b' ') && Some(*b) != padding)
        .map_or(0, |last| last + 1);
    let text = &bytes[..end];
    if text.is_empty() {
        return Err("the text is empty".into());
    }
    if !text.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return Err("not printable text".into());
    }
    Ok(Value::from(String::from_utf8_lossy(text).into_owned()))
}

/// Three bytes, day month year, as "DD.MM.YY". Units store them as numbers or
/// as decimal digits; when both give a date and the dates differ, neither is
/// shown. (The original application takes the numbers.)
fn date(bytes: &[u8]) -> Result<Value, String> {
    let [day, month, year] = bytes else {
        return Err("a date has three bytes".into());
    };
    let valid = |day: u8, month: u8| (1..=31).contains(&day) && (1..=12).contains(&month);
    let numbers =
        (valid(*day, *month) && *year < 30).then(|| format!("{day:02}.{month:02}.{year:02}"));
    let decimal = |b: u8| (b >> 4 <= 9 && b & 0x0F <= 9).then_some((b >> 4) * 10 + (b & 0x0F));
    let digits = match (decimal(*day), decimal(*month), decimal(*year)) {
        (Some(d), Some(m), Some(_)) if valid(d, m) => {
            Some(format!("{day:02X}.{month:02X}.{year:02X}"))
        }
        _ => None,
    };
    match (numbers, digits) {
        (Some(a), Some(b)) if a != b => Err("the date can be read two ways".into()),
        (Some(date), _) | (None, Some(date)) => Ok(Value::from(date)),
        (None, None) => Err("not a date".into()),
    }
}

/// Words in a name that suggest it identifies the car or a person.
const IDENTITY_WORDS: [&str; 7] = ["eid", "pin", "plate", "ssid", "mac", "phone", "address"];

/// The same, wherever they appear inside a word: names are often run together.
const IDENTITY_PARTS: [&str; 10] = [
    "serial",
    "vincode",
    "vinnumber",
    "chassisnumber",
    "imei",
    "imsi",
    "iccid",
    "msisdn",
    "password",
    "immatriculation",
];

/// The words of a name: "UnitSerialNumber" and "unit_serial-number" alike.
fn words(name: &str) -> Vec<String> {
    let characters: Vec<char> = name.chars().collect();
    let mut words = vec![String::new()];
    for (at, &c) in characters.iter().enumerate() {
        if !c.is_alphanumeric() {
            words.push(String::new());
            continue;
        }
        let before = at.checked_sub(1).map(|i| characters[i]);
        let after = characters.get(at + 1);
        let boundary = before.is_some_and(|b| {
            (c.is_uppercase() && (b.is_lowercase() || b.is_numeric()))
                || (c.is_uppercase() && b.is_uppercase() && after.is_some_and(|a| a.is_lowercase()))
                || (c.is_numeric() && b.is_alphabetic())
        });
        if boundary {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut() {
            word.extend(c.to_lowercase());
        }
    }
    words
}

/// Whether a name holds an identity word, or what looks like a VIN itself.
pub fn has_identity_word(name: &str) -> bool {
    data_looks_like_identity(name.as_bytes())
        || words(name).iter().any(|word| {
            IDENTITY_WORDS.contains(&word.as_str())
                || IDENTITY_PARTS.iter().any(|part| word.contains(part))
                // "vin" and "ecuvin", but not "driving" or "vintage"
                || word.ends_with("vin")
        })
}

/// Identifiers that hold the VIN or serial numbers on some cars, outside the
/// standard range: F114, EDA0, ED20 and F13F on Volvo and Polestar. 0004 is
/// the number of the Ethernet announcement that carries the VIN.
const IDENTIFYING: [u16; 5] = [0x0004, 0xED20, 0xEDA0, 0xF114, 0xF13F];

/// The identification identifiers of ISO 14229 (VIN, serial numbers, workshop
/// and tester codes, dates) and those above.
pub fn is_identification(did: u16) -> bool {
    (0xF180..=0xF19F).contains(&did) || IDENTIFYING.contains(&did)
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

    /// Whether the definition alone says the zone may identify the car or a person.
    /// Option switches cannot; free text and numbers can.
    pub fn looks_like_identity(&self, did: u16) -> bool {
        let free = |field: &Field| !field.is_choice();
        let may_hold_text = self.fields.is_empty() || self.fields.iter().any(free);
        is_identification(did)
            || self
                .fields
                .iter()
                .any(|f| f.kind.as_deref() == Some("string_ascii"))
            || (may_hold_text && (has_identity_word(&self.id) || has_identity_word(&self.name)))
            || self
                .fields
                .iter()
                .filter(|f| free(f))
                .any(|f| has_identity_word(&f.name) || has_identity_word(&f.extra_name))
    }
}

/// A long run of capital letters and digits may be a VIN or a serial number.
pub fn data_looks_like_identity(data: &[u8]) -> bool {
    data.split(|b| !(b.is_ascii_uppercase() || b.is_ascii_digit()))
        .any(|run| run.len() >= 17)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file() -> ZoneFile {
        let text = json!({"tx_id": "752", "rx_id": "652", "zones": {
            "A001": {"id": "Lamp", "name": "Lamp", "type": "bool", "form_type": "checkbox", "byte": 0},
            "A002": {"id": "Mode", "name": "Mode", "type": "hex", "form_type": "combobox", "byte": 0,
                "mask": "11111111", "params": [{"value": "0", "name": "Off"}, {"value": "0A", "name": "Ten"}]},
            "A003": {"id": "Capacity", "name": "Capacity", "type": "int", "form_type": "string", "byte": 0},
            "A004": {"id": "Flags", "name": "Flags", "type": "raw", "form_type": "multi", "params": [
                {"name": "High", "byte": 0, "mask": "00000001", "form_type": "checkbox", "available_logic": "active_high"},
                {"name": "Low", "byte": 0, "mask": "00000010", "form_type": "checkbox", "available_logic": "active_low"},
                {"name": "Threshold", "byte": 1, "mask": "0011111111111111", "type": "int", "form_type": "string"},
                {"name": "Broken", "byte": 0, "mask": "00110000", "form_type": "combobox",
                    "params": [{"mask": "00000000", "name": "none"}, {"mask": "00000001", "name": "one"}]}
            ]},
            "A005": {"id": "Sensors", "name": "Sensors", "type": "raw", "form_type": "multi",
                "Parking": {"name": "Parking", "byte": 0, "form_type": "combobox", "mask": "00000011",
                    "params": [{"name": "Absent", "mask": "0000000"}, {"name": "Rear", "mask": "00000001"}]}},
            "A006": {"id": "Blob", "name": "Blob", "type": "raw", "form_type": "string", "byte": 0},
            "A007": {"id": "Label", "name": "Label", "type": "string_ascii", "form_type": "string", "byte": 0},
            "A008": {"id": "Unit_Serial_Number", "name": "Number", "type": "raw", "form_type": "string", "byte": 0},
            "A009": {"id": "Driving_Lights", "name": "Driving lights", "type": "bool", "form_type": "checkbox", "byte": 0},
            "F190": {"id": "Something", "name": "Something", "type": "raw", "form_type": "string", "byte": 0}
        }});
        parse_zone_file(&text.to_string()).unwrap()
    }

    fn values(did: u16, data: &[u8]) -> Vec<Option<Value>> {
        let file = file();
        let zone = file.zones.get(&did).expect("zone in fixture");
        zone.decode(data)
            .into_iter()
            .map(|d| {
                assert_eq!(d.decoded.is_none(), d.reason.is_some(), "{d:?}");
                d.decoded
            })
            .collect()
    }

    #[test]
    fn zone_ids_are_four_hex_digits() {
        assert_eq!(parse_zone_id("F190"), Some(0xF190));
        assert_eq!(parse_zone_id("f190"), Some(0xF190));
        for bad in ["", "F19", "F1900", "+190", "F1 90", "ATZ\r", "ZZZZ"] {
            assert_eq!(parse_zone_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn checkbox_and_combobox() {
        assert_eq!(values(0xA001, &[0x01]), [Some(json!(true))]);
        assert_eq!(values(0xA001, &[0x00]), [Some(json!(false))]);
        assert_eq!(values(0xA001, &[0x05]), [None]);
        assert_eq!(values(0xA002, &[0x0A]), [Some(json!("Ten"))]);
        assert_eq!(values(0xA002, &[0x00]), [Some(json!("Off"))]);
        assert_eq!(values(0xA002, &[0x03]), [None]);
        assert_eq!(values(0xA002, &[]), [None]);
        assert_eq!(values(0xA005, &[0xFD]), [Some(json!("Rear"))]);
        assert_eq!(values(0xA005, &[0x02]), [None]);
    }

    #[test]
    fn numbers_and_nested_fields() {
        assert_eq!(values(0xA003, &[0x32]), [Some(json!(50))]);
        assert_eq!(values(0xA003, &[0x01, 0x00]), [Some(json!(256))]);
        assert_eq!(values(0xA003, &[0; 9]), [None]);
        let flags = values(0xA004, &[0x01, 0xC1, 0x02]);
        assert_eq!(
            flags,
            [
                Some(json!(true)),
                Some(json!(true)),
                Some(json!(258)),
                Some(json!("none"))
            ]
        );
        assert_eq!(values(0xA004, &[0x11, 0, 0])[3], None);
        // too short for the third field: only that one is unknown
        assert_eq!(
            values(0xA004, &[0x02])[..3],
            [Some(json!(false)), Some(json!(false)), None]
        );
    }

    #[test]
    fn a_field_may_list_several_zone_lengths() {
        let text = json!({"zones": {"A00A": {"name": "Flag", "byte": 1, "type": "bool",
            "mask": "00000001", "available_logic": "active_high",
            "form_type": "checkbox", "zoneLength": [3, 4]}}});
        let file = parse_zone_file(&text.to_string()).unwrap();
        let read = |data: &[u8]| file.zones[&0xA00A].decode(data).remove(0).decoded;
        assert_eq!(read(&[0, 1, 0]), Some(json!(true)));
        assert_eq!(read(&[0, 1, 0, 0]), Some(json!(true)));
        assert_eq!(read(&[0, 1]), None);
        assert_eq!(read(&[0, 1, 0, 0, 0]), None);
    }

    #[test]
    fn one_zone_with_two_layouts_reads_only_the_matching_one() {
        let limit = |byte: u8, mask: &str, lengths: Value| {
            json!({"name": "Limit", "byte": byte, "mask": mask, "form_type": "checkbox",
                "available_logic": "active_high", "zoneLength": lengths})
        };
        let text = json!({"zones": {"A00A": {"name": "Electric", "type": "raw", "form_type": "multi",
            "params": [limit(0, "00100000", json!([1, 2])), limit(1, "00000001", json!(4))]}}});
        let file = parse_zone_file(&text.to_string()).unwrap();
        let read = |data: &[u8]| -> Vec<Option<Value>> {
            let fields = file.zones[&0xA00A].decode(data);
            fields.into_iter().map(|f| f.decoded).collect()
        };
        // In the four byte layout, byte 0 means something else.
        assert_eq!(read(&[0x20, 0, 0, 0]), [None, Some(json!(false))]);
        assert_eq!(read(&[0x20, 0]), [Some(json!(true)), None]);
        assert_eq!(read(&[0x20, 0, 0]), [None, None]);
    }

    #[test]
    fn hostile_masks_decode_to_nothing() {
        for mask in ["0".repeat(72), "0".repeat(8), "1".repeat(65), String::new()] {
            let text = json!({"zones": {"A00A": {"name": "x", "byte": 0, "form_type": "combobox",
                "mask": mask, "params": []}}});
            let file = parse_zone_file(&text.to_string()).unwrap();
            assert_eq!(file.zones[&0xA00A].decode(&[0; 9])[0].decoded, None);
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        assert!(parse_zone_file(r#"{"zones": {"A001": null}}"#).is_err());
        assert!(parse_zone_file(r#"{"zones": {"A001": {}, "a001": {}}}"#).is_err());
        assert!(parse_zone_file(r#"{"zones": {"A001": {}, "A001": {}}}"#).is_err());
        assert!(parse_zone_file(r#"{"zones": {"ATZ\r": {}}}"#).is_err());
        let many: Vec<String> = (0..MAX_ZONES + 1)
            .map(|i| format!("\"{i:04X}\": {{}}"))
            .collect();
        let many = format!("{{\"zones\": {{{}}}}}", many.join(","));
        assert!(parse_zone_file(&many).is_err_and(|e| e.contains("zones")));
        let large = " ".repeat(MAX_FILE_BYTES as usize + 1);
        assert!(parse_zone_file(&large).is_err_and(|e| e.contains("large")));
    }

    #[test]
    fn control_characters_in_names_are_escaped() {
        let text = json!({"zones": {"A001": {"name": "a\nsource: vehicle\u{1b}[2J\u{202e}"}}});
        let file = parse_zone_file(&text.to_string()).unwrap();
        let name = &file.zones[&0xA001].name;
        assert!(
            name.chars().all(|c| !c.is_control() && c != '\u{202e}'),
            "{name}"
        );
    }

    #[test]
    fn identity_words_survive_spelling() {
        for name in [
            "UnitSerialNumber",
            "unit-serial",
            "VINCode",
            "vin2",
            "SIMImsi",
            "IMEI",
        ] {
            assert!(has_identity_word(name), "{name}");
        }
        for name in ["Driving lights", "Pinion", "Machine", "Vintage"] {
            assert!(!has_identity_word(name), "{name}");
        }
        assert!(is_identification(0xF180) && is_identification(0xF19F));
        assert!(!is_identification(0xF1A0) && !is_identification(0xF17F));
    }

    #[test]
    fn compact_identity_names() {
        for name in [
            "unitserialnumber",
            "UNITSERIALNUMBER",
            "ecuvin",
            "vincode",
            "moduleimei",
        ] {
            assert!(has_identity_word(name), "{name}");
        }
    }

    #[test]
    fn text_and_raw() {
        assert_eq!(values(0xA007, b"AB 12\0\0"), [Some(json!("AB 12"))]);
        assert_eq!(values(0xA007, &[0x01, 0x41]), [None]);
        assert_eq!(values(0xA006, &[0x01]), [None]);
    }

    #[test]
    fn identity_zones() {
        let file = file();
        for (did, identity) in [
            (0xA001, false),
            (0xA006, false),
            (0xA007, true),
            (0xA008, true),
            (0xA009, false),
            (0xF190, true),
        ] {
            assert_eq!(
                file.zones[&did].looks_like_identity(did),
                identity,
                "{did:04X}"
            );
        }
        assert!(data_looks_like_identity(b"\x01TEST0000000000001"));
        assert!(!data_looks_like_identity(b"TEST-0000-0000-0001"));
        assert!(!data_looks_like_identity(&[0x30; 16]));
    }

    /// One field, written as in a definition file, read against `data`.
    fn read_one(field: Value, data: &[u8]) -> Result<Value, String> {
        let text = json!({"zones": {"A100": field}}).to_string();
        let file = parse_zone_file(&text).unwrap();
        let decoded = file.zones[&0xA100].decode(data).remove(0);
        decoded.decoded.ok_or_else(|| decoded.reason.unwrap())
    }

    /// A field of form "string", with more keys merged in.
    fn string(mut keys: Value) -> Value {
        keys["name"] = json!("x");
        keys["form_type"] = json!("string");
        keys
    }

    #[test]
    fn masked_numbers_are_shifted() {
        let field = |kind: Value| {
            let mut field = string(json!({"byte": 1, "mask": "0000111111110000"}));
            if !kind.is_null() {
                field["type"] = kind;
            }
            field
        };
        for kind in [json!(null), json!("raw"), json!("hex"), json!("int")] {
            assert_eq!(read_one(field(kind), &[0, 0xFA, 0xB7]), Ok(json!(0xAB)));
        }
        // The width comes from the highest bit of the mask, as in the original.
        let narrow = string(json!({"byte": 0, "mask": "0000000000001111"}));
        assert_eq!(read_one(narrow, &[0x0C]), Ok(json!(12)));
    }

    #[test]
    fn mileage_is_a_tenth() {
        let whole = string(json!({"byte": 0, "type": "mileage"}));
        assert_eq!(read_one(whole, &[0x00, 0x30, 0x39]), Ok(json!(1234.5)));
        let part =
            string(json!({"byte": 1, "type": "mileage", "mask": "111111111111111111111111"}));
        assert_eq!(read_one(part, &[9, 0x00, 0x30, 0x39]), Ok(json!(1234.5)));
    }

    #[test]
    fn byte_ranges_give_hex_text_or_a_date() {
        let range = |kind: &str, length: u32| {
            string(json!({"byte": 1, "byte_range": length, "type": kind}))
        };
        assert_eq!(
            read_one(range("raw", 2), &[9, 0x0A, 0xBC, 9]),
            Ok(json!("0ABC"))
        );
        assert_eq!(read_one(range("zi_sup", 1), &[9, 0x03]), Ok(json!("03")));
        assert_eq!(
            read_one(range("zi_cal", 3), &[9, 1, 2, 3]),
            Ok(json!("9601020380"))
        );
        assert_eq!(
            read_one(range("string_ascii", 4), b"_AB  _"),
            Ok(json!("AB"))
        );
        let mut padded = range("string_ascii", 4);
        padded["padding_byte"] = json!("2D");
        assert_eq!(read_one(padded, b"_AB--"), Ok(json!("AB")));
        assert!(read_one(range("raw", 2), &[9, 1]).is_err());
        assert!(read_one(range("strange", 1), &[9, 1]).is_err());
        let mut masked = range("raw", 1);
        masked["mask"] = json!("11111111");
        assert!(read_one(masked, &[9, 1]).is_err());
    }

    #[test]
    fn a_date_that_can_be_read_two_ways_is_not_shown() {
        let date = |data: &[u8]| read_one(string(json!({"type": "string_date"})), data);
        // only as numbers: 30 October 2020
        assert_eq!(date(&[0x1E, 0x0A, 0x14]), Ok(json!("30.10.20")));
        // only as decimal digits
        assert_eq!(date(&[0x14, 0x03, 0x99]), Ok(json!("14.03.99")));
        // the same either way
        assert_eq!(date(&[0x05, 0x06, 0x07]), Ok(json!("05.06.07")));
        // 18.03.25 or 12.03.19
        assert!(date(&[0x12, 0x03, 0x19]).is_err_and(|e| e.contains("two ways")));
        assert!(date(&[0xFF, 0xFF, 0xFF]).is_err());
        assert!(date(&[1, 2]).is_err());
    }

    #[test]
    fn scale_offset_and_sign_are_applied() {
        let scaled = |signed: bool| {
            string(json!({"byte": 0, "mask": "1111111111111111", "type": "raw",
                "scale": 0.01, "offset": -180, "decimals": 2, "min": 0, "max": 1, "signed": signed}))
        };
        assert_eq!(read_one(scaled(false), &[0x46, 0x50]), Ok(json!(0.0)));
        assert_eq!(read_one(scaled(false), &[0x00, 0x07]), Ok(json!(-179.93)));
        assert_eq!(read_one(scaled(true), &[0xFF, 0xFF]), Ok(json!(-180.01)));
        let signed = string(json!({"mask": "00111100", "signed": true}));
        assert_eq!(read_one(signed, &[0b0011_1000]), Ok(json!(-2)));
    }

    #[test]
    fn what_cannot_be_applied_is_refused() {
        for keys in [
            json!({"mask": "11111111", "scale": 0}),
            json!({"mask": "11111111", "scale": "2"}),
            json!({"mask": "11111111", "offset": 4}),
            json!({"mask": "11111111", "decimals": 1}),
            json!({"scale": 2}),
            json!({"signed": true}),
            json!({"mask": "10100000", "signed": true}),
            json!({"mask": "11111111", "scale": 2, "type": "mileage"}),
            json!({"byte": 1, "type": "int"}),
        ] {
            assert!(read_one(string(keys.clone()), &[1, 1]).is_err(), "{keys}");
        }
        let choice = json!({"name": "x", "form_type": "combobox", "mask": "11111111",
            "scale": 2, "params": [{"value": "01", "name": "One"}]});
        assert!(read_one(choice, &[1]).is_err());
    }

    #[test]
    fn an_unknown_key_stops_its_field_only() {
        for key in ["numeric", "unit", "multiplier"] {
            let mut field = string(json!({"mask": "11111111"}));
            field[key] = json!("1");
            assert!(
                read_one(field, &[1]).is_err_and(|e| e.contains(key)),
                "{key}"
            );
        }
        let text = json!({"zones": {"A100": {"name": "x", "form_type": "multi", "params": [
            {"name": "a", "form_type": "string", "mask": "11111111", "gain": 2},
            {"name": "b", "form_type": "string", "mask": "11111111", "comment": "", "id": "b"}
        ]}}});
        let file = parse_zone_file(&text.to_string()).unwrap();
        let fields = file.zones[&0xA100].decode(&[7]);
        assert_eq!(
            (&fields[0].decoded, &fields[1].decoded),
            (&None, &Some(json!(7)))
        );
    }

    #[test]
    fn choices_may_come_from_a_shared_list() {
        let text = json!({"enums": {"sources": [{"mask": "00000001", "name": "Radio"}]},
        "zones": {
            "A100": {"name": "x", "form_type": "combobox", "mask": "11111111", "params_ref": "sources"},
            "A101": {"name": "y", "form_type": "combobox", "mask": "11111111", "params_ref": "missing"}
        }});
        let file = parse_zone_file(&text.to_string()).unwrap();
        assert_eq!(
            file.zones[&0xA100].decode(&[1])[0].decoded,
            Some(json!("Radio"))
        );
        let missing = file.zones[&0xA101].decode(&[1]).remove(0);
        assert!(missing.reason.unwrap().contains("list"));
    }

    #[test]
    fn a_checkbox_of_type_raw_with_a_mask() {
        let field = json!({"name": "x", "form_type": "checkbox", "type": "raw", "byte": 1,
            "mask": "00000100", "available_logic": "active_high"});
        assert_eq!(read_one(field.clone(), &[0, 4]), Ok(json!(true)));
        assert_eq!(read_one(field, &[4, 0]), Ok(json!(false)));
        // The original reads one byte: a wider mask would mean something else there.
        let wide = json!({"name": "x", "form_type": "checkbox", "mask": "0000000100000000",
            "available_logic": "active_high"});
        assert!(read_one(wide, &[1, 0]).is_err());
    }

    #[test]
    fn choices_under_a_partial_mask_are_compared_in_place() {
        let choice = |mask: &str, params: Value| json!({"name": "x", "form_type": "combobox", "mask": mask, "params": params});
        let in_place = choice(
            "00001100",
            json!([
            {"value": "0", "name": "Off"}, {"value": "4", "name": "Low"}, {"value": "08", "name": "High"}]),
        );
        assert_eq!(read_one(in_place.clone(), &[0xF7]), Ok(json!("Low")));
        assert_eq!(read_one(in_place, &[0x08]), Ok(json!("High")));
        // Numbered from the field's lowest bit: only zero means the same either way.
        let shifted = choice(
            "00000110",
            json!([
            {"value": "0", "name": "A"}, {"value": "1", "name": "B"}, {"value": "2", "name": "C"}]),
        );
        assert_eq!(read_one(shifted.clone(), &[0x00]), Ok(json!("A")));
        assert!(read_one(shifted, &[0x02]).is_err());
    }

    #[test]
    fn an_impossible_choice_does_not_hide_the_others() {
        let field = json!({"name": "x", "form_type": "combobox", "mask": "00110000", "params": [
            {"mask": "00010000", "name": "One"}, {"mask": "11000000", "name": "Outside"},
            {"name": "No value"}, {"value": "zz", "name": "Not hex"}]});
        assert_eq!(read_one(field, &[0x10]), Ok(json!("One")));
    }

    #[test]
    fn included_zones_replace_those_of_the_file() {
        let text = json!({"include_zone_object": "./data/Ident.json", "enums": {
                "e": [{"mask": "00000001", "name": "One"}]},
            "zones": {"F080": {"name": "Unknown zone"}, "A100": {"name": "kept"}}});
        let mut file = parse_zone_file(&text.to_string()).unwrap();
        assert_eq!(file.include.as_deref(), Some("./data/Ident.json"));
        let included = json!({
            "F080": {"name": "ZA Zone", "form_type": "combobox", "mask": "11111111", "params_ref": "e"}});
        file.add_included(&included.to_string()).unwrap();
        assert_eq!(file.zones[&0xF080].name, "ZA Zone");
        assert_eq!(
            file.zones[&0xF080].decode(&[1])[0].decoded,
            Some(json!("One"))
        );
        assert_eq!(file.zones.len(), 2);
        assert!(file.add_included("[]").is_err());
    }
}
