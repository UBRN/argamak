//! OBD-II and UDS: matching replies to requests, and decoding standard values.

use crate::elm::ElmError;
use crate::guard::Request;
use serde::Serialize;

/// Words for the negative response codes a read can get.
pub fn refusal(code: u8) -> String {
    let words = match code {
        0x10 => "general reject",
        0x11 => "service not supported",
        0x12 => "subfunction not supported",
        0x13 => "wrong message length",
        0x14 => "response too long",
        0x21 => "busy, repeat later",
        0x22 => "conditions not correct",
        0x31 => "not available (request out of range)",
        0x33 => "security access required",
        0x78 => "response pending",
        0x7E => "subfunction not supported in this session",
        0x7F => "service not supported in this session",
        _ => "negative response",
    };
    format!("{words} (0x{code:02X})")
}

/// The final answer in what one control unit sent for a request. Every message
/// must belong to the request; "response pending" may only come before it.
pub fn match_reply(request: &Request, messages: Vec<Vec<u8>>) -> Result<Vec<u8>, ElmError> {
    let sent = request.bytes();
    let service = sent[0];
    // Bytes after the service that the unit repeats, and whether data must follow.
    let (echo, needs_data) = match service {
        0x01 => (&sent[1..2], true),
        0x22 => (&sent[1..3], true),
        0x19 => (&sent[1..2], true),
        0x10 => (&sent[1..2], false),
        _ => (&sent[..0], false),
    };

    let mut answer = None;
    let mut pending = false;
    for message in messages {
        if answer.is_some() {
            return Err(ElmError::Mismatch);
        }
        match message[..] {
            [0x7F, about, 0x78] if about == service => pending = true,
            [0x7F, about, code] if about == service => answer = Some(Err(ElmError::Negative(code))),
            [first, ..] if first == service + 0x40 && message[1..].starts_with(echo) => {
                if needs_data && message.len() == 1 + echo.len() {
                    return Err(ElmError::Empty);
                }
                answer = Some(Ok(message));
            }
            _ => return Err(ElmError::Mismatch),
        }
    }
    answer.unwrap_or(Err(if pending {
        ElmError::Pending
    } else {
        ElmError::Empty
    }))
}

pub struct Sensor {
    pub name: &'static str,
    pub pid: u8,
    pub unit: &'static str,
    len: usize,
    formula: fn(&[u8]) -> f64,
}

fn percent(d: &[u8]) -> f64 {
    f64::from(d[0]) * 100.0 / 255.0
}

fn trim(d: &[u8]) -> f64 {
    (f64::from(d[0]) - 128.0) * 100.0 / 128.0
}

fn plain(d: &[u8]) -> f64 {
    f64::from(d[0])
}

fn celsius(d: &[u8]) -> f64 {
    f64::from(d[0]) - 40.0
}

fn word(d: &[u8]) -> f64 {
    f64::from(u16::from_be_bytes([d[0], d[1]]))
}

const fn s(
    name: &'static str,
    pid: u8,
    unit: &'static str,
    len: usize,
    formula: fn(&[u8]) -> f64,
) -> Sensor {
    Sensor {
        name,
        pid,
        unit,
        len,
        formula,
    }
}

/// Standard mode 01 parameters (SAE J1979).
pub const SENSORS: &[Sensor] = &[
    s("rpm", 0x0C, "rpm", 2, |d| word(d) / 4.0),
    s("coolant_temp", 0x05, "degC", 1, celsius),
    s("engine_load", 0x04, "%", 1, percent),
    s("short_fuel_trim_b1", 0x06, "%", 1, trim),
    s("long_fuel_trim_b1", 0x07, "%", 1, trim),
    s("intake_map", 0x0B, "kPa", 1, plain),
    s("intake_air_temp", 0x0F, "degC", 1, celsius),
    s("timing_advance", 0x0E, "deg", 1, |d| plain(d) / 2.0 - 64.0),
    s("vehicle_speed", 0x0D, "km/h", 1, plain),
    s("maf", 0x10, "g/s", 2, |d| word(d) / 100.0),
    s("control_module_voltage", 0x42, "V", 2, |d| word(d) / 1000.0),
];

impl Sensor {
    /// Where a car states a wider range for this value: the parameter, its
    /// data length and the byte that holds the range.
    pub fn range_parameter(&self) -> Option<(u8, usize, usize)> {
        match self.pid {
            0x0B => Some((0x4F, 4, 3)),
            0x10 => Some((0x50, 4, 0)),
            _ => None,
        }
    }

    /// `range` is the car's byte from [`Sensor::range_parameter`], 0 for none.
    pub fn decode(&self, data: &[u8], range: u8) -> Result<f64, ElmError> {
        match data.len().cmp(&self.len) {
            std::cmp::Ordering::Less => return Err(ElmError::Truncated),
            std::cmp::Ordering::Greater => return Err(ElmError::Garbled),
            std::cmp::Ordering::Equal => {}
        }
        // The range byte is the full scale divided by 10, in the value's unit.
        let full = f64::from(range) * 10.0;
        Ok(match self.pid {
            0x0B if range != 0 => plain(data) * full / 255.0,
            0x10 if range != 0 => word(data) * full / 65535.0,
            _ => (self.formula)(data),
        })
    }
}

pub fn sensor(name: &str) -> Option<&'static Sensor> {
    SENSORS.iter().find(|s| s.name == name)
}

/// Whether `pid` is marked in the support bitmap that starts after `base`.
pub fn bitmap_has(base: u8, bitmap: [u8; 4], pid: u8) -> bool {
    match pid.checked_sub(base) {
        Some(offset @ 1..=32) => u32::from_be_bytes(bitmap) & (1 << (32 - offset)) != 0,
        _ => false,
    }
}

fn code_text(high: u8, low: u8) -> String {
    let letter = ['P', 'C', 'B', 'U'][usize::from(high >> 6)];
    format!("{letter}{}{:X}{low:02X}", (high >> 4) & 0x3, high & 0xF)
}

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
            _ => Ok(code_text(high, low)),
        })
        .collect()
}

/// A fault code of one module, with the status bits that were asked for.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ModuleCode {
    /// The code with its failure type, such as "B1003-55".
    pub code: String,
    /// The whole status byte, two hex digits.
    pub status: String,
    /// The test fails now.
    pub active: bool,
    /// The code is confirmed: it is kept in the module's memory.
    pub stored: bool,
}

/// One positive reply to service 19 02: the status bits the module reports at
/// all, and records of three code bytes and a status byte.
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
                code: format!("{}-{kind:02X}", code_text(high, middle)),
                status: format!("{status:02X}"),
                active: status & 0x01 != 0,
                stored: status & 0x08 != 0,
            }),
        })
        .collect::<Result<_, _>>()?;
    Ok((*reported, codes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(request: Request, messages: &[&[u8]]) -> Result<Vec<u8>, ElmError> {
        match_reply(&request, messages.iter().map(|m| m.to_vec()).collect())
    }

    #[test]
    fn a_reply_must_belong_to_its_request() {
        let did = || Request::read_identifier(0xF190);
        let wrong: [&[u8]; 5] = [
            &[0x62, 0xF1, 0x8C, 0x41], // other identifier
            &[0x41, 0x0C, 0x00, 0x00], // other service
            &[0x7F, 0x10, 0x31],       // refusal of another service
            &[0x7F, 0x22],             // refusal cut off
            &[0x62, 0xF1],             // identifier cut off
        ];
        for message in wrong {
            assert_eq!(
                run(did(), &[message]),
                Err(ElmError::Mismatch),
                "{message:02X?}"
            );
        }
        let speed: &[u8] = &[0x41, 0x0D, 0x00];
        assert_eq!(
            run(Request::current_data(0x0C), &[speed]),
            Err(ElmError::Mismatch)
        );
        // one unit gives one final answer
        let answer: &[u8] = &[0x62, 0xF1, 0x90, 0x41];
        assert_eq!(run(did(), &[answer, answer]), Err(ElmError::Mismatch));
        let wait: &[u8] = &[0x7F, 0x22, 0x78];
        assert_eq!(run(did(), &[answer, wait]), Err(ElmError::Mismatch));
    }

    #[test]
    fn refusals_and_pending() {
        let did = || Request::read_identifier(0xF190);
        assert_eq!(
            run(did(), &[&[0x7F, 0x22, 0x31]]),
            Err(ElmError::Negative(0x31))
        );
        assert_eq!(run(did(), &[&[0x7F, 0x22, 0x78]]), Err(ElmError::Pending));
        let answer: &[u8] = &[0x62, 0xF1, 0x90, 0x41];
        assert_eq!(
            run(did(), &[&[0x7F, 0x22, 0x78], answer]),
            Ok(answer.to_vec())
        );
        // a short session answer is accepted
        assert!(run(Request::extended_session(), &[&[0x50, 0x03]]).is_ok());
    }

    #[test]
    fn an_answer_without_data_is_not_a_success() {
        let did = Request::read_identifier(0xF190);
        assert_eq!(run(did, &[&[0x62, 0xF1, 0x90]]), Err(ElmError::Empty));
        let rpm = Request::current_data(0x0C);
        assert_eq!(run(rpm, &[&[0x41, 0x0C]]), Err(ElmError::Empty));
        assert_eq!(run(Request::stored_codes(), &[]), Err(ElmError::Empty));
    }

    #[test]
    fn sensor_formulas() {
        let cases: [(&str, &[u8], f64); 11] = [
            ("rpm", &[0x1A, 0xF8], 1726.0),
            ("coolant_temp", &[0x7B], 83.0),
            ("engine_load", &[0xFF], 100.0),
            ("short_fuel_trim_b1", &[0x80], 0.0),
            ("long_fuel_trim_b1", &[0xC0], 50.0),
            ("intake_map", &[0x64], 100.0),
            ("intake_air_temp", &[0x00], -40.0),
            ("timing_advance", &[0x90], 8.0),
            ("vehicle_speed", &[0x50], 80.0),
            ("maf", &[0x01, 0xF4], 5.0),
            ("control_module_voltage", &[0x36, 0xB0], 14.0),
        ];
        for (name, data, value) in cases {
            let found = sensor(name).unwrap_or_else(|| panic!("no sensor {name}"));
            assert_eq!(found.decode(data, 0), Ok(value), "{name}");
        }
        let rpm = sensor("rpm").unwrap();
        assert_eq!(rpm.decode(&[0x1A], 0), Err(ElmError::Truncated));
        assert_eq!(rpm.decode(&[0x1A, 0, 0], 0), Err(ElmError::Garbled));
    }

    #[test]
    fn wider_ranges_scale_the_value() {
        let near = |value: Result<f64, ElmError>, wanted: f64| {
            assert!((value.unwrap() - wanted).abs() < 0.01, "{wanted}");
        };
        near(sensor("intake_map").unwrap().decode(&[0x7F], 0x4D), 383.49);
        near(sensor("maf").unwrap().decode(&[0xE2, 0x90], 0x64), 885.02);
        near(sensor("coolant_temp").unwrap().decode(&[0x7B], 0x64), 83.0);
    }

    #[test]
    fn support_bitmaps() {
        let bitmap = [0x80, 0x00, 0x00, 0x01];
        assert!(bitmap_has(0x00, bitmap, 0x01));
        assert!(bitmap_has(0x00, bitmap, 0x20));
        assert!(!bitmap_has(0x00, bitmap, 0x02));
        assert!(bitmap_has(0x40, [0x40, 0, 0, 0], 0x42));
        assert!(!bitmap_has(0x40, [0x40, 0, 0, 0], 0x02));
    }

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
