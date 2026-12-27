//! Which zones may say whose car it is. Names, numbers and the data itself are all looked at,
//! because no single one of them is enough.

use super::Zone;
use super::field::Field;
use crate::common::ZoneId;

/// Words in a name that suggest it identifies the car or a person.
const IDENTITY_WORDS: [&str; 7] = ["eid", "pin", "plate", "ssid", "mac", "phone", "address"];

/// The same, wherever they appear inside a word: names are often run together.
const IDENTITY_PARTS: [&str; 11] = [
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
    // who coded the unit, where and when
    "traceability",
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
        let before = at.checked_sub(1).and_then(|i| characters.get(i));
        let after = characters.get(at.saturating_add(1));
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
const IDENTIFYING: [ZoneId; 5] = [0x0004, 0xED20, 0xEDA0, 0xF114, 0xF13F];

/// The identification identifiers of ISO 14229 (VIN, serial numbers, workshop
/// and tester codes, dates) and those above.
pub fn is_identification(did: ZoneId) -> bool {
    (0xF180..=0xF19F).contains(&did) || IDENTIFYING.contains(&did)
}

impl Zone {
    /// Whether the definition alone says the zone may identify the car or a person.
    /// Option switches cannot; free text and numbers can.
    pub fn looks_like_identity(&self, did: ZoneId) -> bool {
        let free = |field: &Field| !field.is_choice();
        let may_hold_text = self.fields.is_empty() || self.fields.iter().any(free);
        is_identification(did)
            || self.fields.iter().any(Field::is_text)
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
