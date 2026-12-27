//! How bytes and zone numbers are written, and how foreign text is made safe to show.

/// The number of one zone of a control unit: a UDS data identifier.
pub type ZoneId = u16;

/// A zone id from a client or a file: exactly four hex digits.
pub fn parse_zone_id(text: &str) -> Option<ZoneId> {
    if text.len() != 4 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(text, 16).ok()
}

/// Bytes as "0A F1".
pub fn hex(bytes: &[u8]) -> String {
    let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    pairs.join(" ")
}

/// The bytes that [`hex`] wrote; `None` for anything else.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    text.split_whitespace()
        .map(|pair| match pair.len() {
            2 if pair.bytes().all(|b| b.is_ascii_hexdigit()) => u8::from_str_radix(pair, 16).ok(),
            _ => None,
        })
        .collect()
}

/// The two bytes of a fault code as workshops write them: "P0171".
pub fn fault_code(high: u8, low: u8) -> String {
    let letter = ['P', 'C', 'B', 'U'][usize::from(high >> 6)];
    format!("{letter}{}{:X}{low:02X}", (high >> 4) & 0x3, high & 0xF)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_ids_are_four_hex_digits() {
        assert_eq!(parse_zone_id("F190"), Some(0xF190));
        assert_eq!(parse_zone_id("f190"), Some(0xF190));
        for bad in ["", "F19", "F1900", "+190", "F1 90", "ATZ\r", "ZZZZ"] {
            assert_eq!(parse_zone_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn bytes_survive_being_written_and_read() {
        assert_eq!(hex(&[0x0A, 0xF1]), "0A F1");
        assert_eq!(from_hex("0A F1"), Some(vec![0x0A, 0xF1]));
        for bad in ["0", "0AF1", "+A", "zz"] {
            assert_eq!(from_hex(bad), None, "{bad:?}");
        }
    }
}
