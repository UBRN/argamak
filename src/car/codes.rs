//! Fault codes: the standard lists of services 03, 07 and 0A, and the list of one module.

use super::error::ElmError;
use super::guard::FAULT_MASK;
use crate::common::{fault_code, hex};
use serde::{Serialize, Serializer};

/// Fault codes from one positive reply to service 03, 07 or 0A on CAN: the
/// service, a count, and exactly that many two-byte codes.
pub fn decode_codes(message: &[u8]) -> Result<Vec<String>, ElmError> {
    let [_, count, pairs @ ..] = message else {
        return Err(ElmError::Truncated);
    };
    match pairs.len().cmp(&(usize::from(*count) * 2)) {
        std::cmp::Ordering::Less => return Err(ElmError::Truncated),
        std::cmp::Ordering::Greater => return Err(ElmError::Garbled),
        std::cmp::Ordering::Equal => {}
    }
    pairs
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[high, low]| match (high, low) {
            // A counted code cannot be empty.
            (0, 0) => Err(ElmError::Garbled),
            _ => Ok(fault_code(high, low)),
        })
        .collect()
}

/// A fault code of one module, with the status bits that were asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModuleCode {
    /// The code and its failure type as the module sends them. They always stand beside the name: a maker
    /// may write its codes in another way, and then only the bytes are right.
    #[serde(rename = "raw", serialize_with = "as_hex")]
    pub bytes: [u8; 3],
    /// The code with its failure type, such as "B1003-55".
    pub code: String,
    /// The whole status byte, two hex digits.
    pub status: String,
    /// The test fails now.
    pub active: bool,
    /// The code is confirmed: it is kept in the module's memory.
    pub stored: bool,
    /// The status fits neither what was asked for nor what the module says it can report, so nobody
    /// knows whether the code is active or stored.
    #[serde(skip)]
    pub doubtful: bool,
}

fn as_hex<S: Serializer>(bytes: &[u8; 3], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&hex(bytes))
}

/// One positive reply to service 19 02: the status bits the module reports at
/// all, and records of three code bytes and a status byte.
///
/// A module gives the records that have one of the bits asked for, with their whole status, and
/// leaves bits at zero that it does not support (ISO 14229-1). Some give every record they have,
/// whatever is asked. So a record without a bit that was asked for is honest as long as the module
/// supports the bits it has.
pub fn decode_module_codes(message: &[u8]) -> Result<(u8, Vec<ModuleCode>), ElmError> {
    let [_, _, reported, records @ ..] = message else {
        return Err(ElmError::Truncated);
    };
    let (records, rest) = records.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(ElmError::Truncated);
    }
    let codes = records
        .iter()
        .map(|&[high, middle, kind, status]| match (high, middle, kind) {
            (0, 0, 0) => Err(ElmError::Garbled),
            _ => Ok(ModuleCode {
                bytes: [high, middle, kind],
                code: format!("{}-{kind:02X}", fault_code(high, middle)),
                status: format!("{status:02X}"),
                active: status & 0x01 != 0,
                stored: status & 0x08 != 0,
                doubtful: status & FAULT_MASK == 0 && status & !*reported != 0,
            }),
        })
        .collect::<Result<_, _>>()?;
    Ok((*reported, codes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_codes_match_their_count_exactly() {
        assert_eq!(
            decode_codes(&[0x43, 0x01, 0x01, 0x71]),
            Ok(vec!["P0171".into()])
        );
        assert_eq!(decode_codes(&[0x43, 0x00]), Ok(vec![]));
        let kinds = [0x47, 0x03, 0x43, 0x21, 0x81, 0x00, 0xC1, 0x23];
        let expected = vec!["C0321".into(), "B0100".into(), "U0123".into()];
        assert_eq!(decode_codes(&kinds), Ok(expected));
        for short in [&[0x43][..], &[0x43, 0x02, 0x01, 0x71]] {
            assert_eq!(decode_codes(short), Err(ElmError::Truncated));
        }
        for wrong in [&[0x43, 0x00, 0x00, 0x55][..], &[0x43, 0x01, 0x00, 0x00]] {
            assert_eq!(decode_codes(wrong), Err(ElmError::Garbled));
        }
    }
}
