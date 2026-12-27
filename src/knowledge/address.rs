//! CAN identifiers: the address a control unit is asked on, and the one it answers on.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A CAN identifier: 11 bits, written as three hex digits, or 29 bits, written
/// as eight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CanId {
    extended: bool,
    value: u32,
}

impl CanId {
    /// An 11-bit identifier; higher bits are dropped.
    pub const fn standard(value: u16) -> CanId {
        CanId {
            extended: false,
            value: (value & 0x7FF) as u32,
        }
    }

    pub fn parse(text: &str) -> Option<CanId> {
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let (extended, highest) = match text.len() {
            3 => (false, 0x7FF),
            8 => (true, 0x1FFF_FFFF),
            _ => return None,
        };
        let value = u32::from_str_radix(text, 16).ok()?;
        (value <= highest).then_some(CanId { extended, value })
    }

    /// The bits of a 29-bit identifier that an adapter takes as its header, and the five above.
    pub fn split(self) -> (u32, u32) {
        (self.value & 0x00FF_FFFF, self.value >> 24)
    }

    pub fn is_extended(self) -> bool {
        self.extended
    }

    /// One of the identifiers ISO 15765-4 gives to answers of standard OBD.
    pub fn is_obd_answer(self) -> bool {
        !self.extended && (0x7E8..=0x7EF).contains(&self.value)
    }
}

impl std::fmt::Display for CanId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.extended {
            true => write!(f, "{:08X}", self.value),
            false => write!(f, "{:03X}", self.value),
        }
    }
}

impl Serialize for CanId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CanId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<CanId, D::Error> {
        let text = String::deserialize(deserializer)?;
        CanId::parse(&text).ok_or_else(|| {
            serde::de::Error::custom("a CAN address is three hex digits up to 7FF, or eight")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_identifiers_parse() {
        assert!(CanId::parse("752").is_some() && CanId::parse("7FF").is_some());
        assert_eq!(CanId::parse("1DD01A01").unwrap().to_string(), "1DD01A01");
        for bad in [
            "800", "75", "0752", "+52", "7 2", "752\r", "20000000", "+DD01A01",
        ] {
            assert_eq!(CanId::parse(bad), None, "{bad:?}");
        }
    }
}
