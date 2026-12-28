//! How numbers are written in the knowledge files and in results: as hex digits in quotes, the way
//! every other project on cars writes them.

use crate::common::{ZoneId, parse_zone_id};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serializer};

fn zone_from(text: &str) -> Option<ZoneId> {
    parse_zone_id(text)
}

/// Pairs of digits side by side: "9809154880".
fn bytes_from(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if digits.is_empty() || !digits.len().is_multiple_of(2) || !digits.is_ascii() {
        return None;
    }
    let pairs = digits.chunks(2).map(|pair| {
        let pair = std::str::from_utf8(pair).ok()?;
        pair.bytes()
            .all(|b| b.is_ascii_hexdigit())
            .then(|| u8::from_str_radix(pair, 16).ok())?
    });
    pairs.collect()
}

fn digits(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

pub mod zone {
    use super::*;

    pub fn serialize<S: Serializer>(zone: &ZoneId, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{zone:04X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ZoneId, D::Error> {
        let text = String::deserialize(d)?;
        zone_from(&text).ok_or_else(|| D::Error::custom("a zone is four hex digits, like \"F190\""))
    }
}

pub mod zones {
    use super::*;

    pub fn serialize<S: Serializer>(zones: &[ZoneId], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(zones.iter().map(|zone| format!("{zone:04X}")))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ZoneId>, D::Error> {
        let texts: Vec<String> = Vec::deserialize(d)?;
        let zones: Option<Vec<ZoneId>> = texts.iter().map(|text| zone_from(text)).collect();
        zones.ok_or_else(|| D::Error::custom("a zone is four hex digits, like \"F190\""))
    }
}

pub mod maybe_zone {
    use super::*;

    pub fn serialize<S: Serializer>(zone: &Option<ZoneId>, s: S) -> Result<S::Ok, S::Error> {
        match zone {
            Some(zone) => super::zone::serialize(zone, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ZoneId>, D::Error> {
        super::zone::deserialize(d).map(Some)
    }
}

/// One byte: two hex digits.
pub mod maybe_byte {
    use super::*;

    pub fn serialize<S: Serializer>(byte: &Option<u8>, s: S) -> Result<S::Ok, S::Error> {
        match byte {
            Some(byte) => s.serialize_str(&digits(&[*byte])),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
        let text = String::deserialize(d)?;
        match bytes_from(&text).as_deref() {
            Some(&[byte]) => Ok(Some(byte)),
            _ => Err(D::Error::custom(
                "an address is two hex digits, like \"12\"",
            )),
        }
    }
}

pub mod byte_lists {
    use super::*;

    pub fn serialize<S: Serializer>(lists: &[Vec<u8>], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(lists.iter().map(|bytes| digits(bytes)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<u8>>, D::Error> {
        let texts: Vec<String> = Vec::deserialize(d)?;
        let lists: Option<Vec<Vec<u8>>> = texts.iter().map(|text| bytes_from(text)).collect();
        lists.ok_or_else(|| D::Error::custom("bytes are pairs of hex digits, like \"98091548\""))
    }
}

/// Bits of a field: hex digits, two for each byte.
pub mod bits {
    use super::*;

    pub fn serialize<S: Serializer>(bits: &u64, s: S) -> Result<S::Ok, S::Error> {
        let bytes = bits.to_be_bytes();
        let first = bytes.iter().position(|b| *b != 0).unwrap_or(7);
        s.serialize_str(&digits(bytes.get(first..).unwrap_or_default()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let text = String::deserialize(d)?;
        let bytes = bytes_from(&text).filter(|bytes| bytes.len() <= 8);
        let bytes = bytes.ok_or_else(|| {
            D::Error::custom("bits are pairs of hex digits, at most eight pairs, like \"0F\"")
        })?;
        Ok(bytes.iter().fold(0, |all, b| all << 8 | u64::from(*b)))
    }
}

/// A coding key: four hex digits. It is not repeated in results.
pub mod key {
    use super::*;

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
        let text = String::deserialize(d)?;
        let key = zone_from(&text);
        key.map(Some)
            .ok_or_else(|| D::Error::custom("a coding key is four hex digits"))
    }
}
