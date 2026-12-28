//! What a car keeps and says about itself in standard OBD-II (SAE J1979): the warning light and which
//! self-tests are done (01 01), test results (06), and the vehicle number and calibrations (09).

use super::error::ElmError;
use crate::common::{fault_code, hex};
use serde::Serialize;

/// A test the car makes of its own parts.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Monitor {
    pub name: &'static str,
    /// Whether it has been completed since the codes were cleared last.
    pub complete: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Readiness {
    /// The engine warning light is told to be on.
    pub lamp_on: bool,
    /// How many confirmed codes this unit counts.
    pub codes: u8,
    /// "spark" or "compression".
    pub ignition: &'static str,
    /// Only those this car has.
    pub monitors: Vec<Monitor>,
}

const ALWAYS: [&str; 3] = ["misfire", "fuel system", "components"];
/// One place stands for both, and does not tell which of them the car has.
const GAS_OR_VALVES: &str = "exhaust gas recirculation and/or variable valve timing";
const SPARK: [Option<&str>; 8] = [
    Some("catalyst"),
    Some("heated catalyst"),
    Some("evaporative system"),
    Some("secondary air"),
    // Older cars used this place for the refrigerant of the air conditioning.
    Some("particulate filter"),
    Some("oxygen sensor"),
    Some("oxygen sensor heater"),
    Some(GAS_OR_VALVES),
];
const COMPRESSION: [Option<&str>; 8] = [
    Some("hydrocarbon catalyst"),
    Some("nitrogen oxide aftertreatment"),
    None,
    Some("boost pressure"),
    None,
    Some("exhaust gas sensor"),
    Some("particulate filter"),
    Some(GAS_OR_VALVES),
];

/// The four data bytes of parameter 01.
pub fn readiness(data: &[u8]) -> Result<Readiness, ElmError> {
    let &[light, always, has, open] = data else {
        return Err(match data.len() < 4 {
            true => ElmError::Truncated,
            false => ElmError::Garbled,
        });
    };
    let bit = |byte: u8, at: usize| byte.checked_shr(at as u32).unwrap_or_default() & 1 == 1;
    let (ignition, names) = match bit(always, 3) {
        false => ("spark", SPARK),
        true => ("compression", COMPRESSION),
    };
    let first = ALWAYS.iter().enumerate();
    // The upper half of the byte says which of the three are not complete.
    let first = first.map(|(at, name)| (*name, bit(always, at), bit(always >> 4, at)));
    let rest = names.iter().enumerate();
    let rest = rest.filter_map(|(at, name)| Some(((*name)?, bit(has, at), bit(open, at))));
    let monitors = first.chain(rest).filter(|(_, there, _)| *there);
    Ok(Readiness {
        lamp_on: bit(light, 7),
        codes: light & 0x7F,
        ignition,
        monitors: monitors
            .map(|(name, _, open)| Monitor {
                name,
                complete: !open,
            })
            .collect(),
    })
}

/// The code that made the car keep a freeze frame; `None` when it kept none.
pub fn code_of_frame(data: &[u8]) -> Result<Option<String>, ElmError> {
    match *data {
        [0, 0] => Ok(None),
        [high, low] => Ok(Some(fault_code(high, low))),
        [] | [_] => Err(ElmError::Truncated),
        _ => Err(ElmError::Garbled),
    }
}

/// One test: what was measured, and between what it has to be. The numbers are as the car sends them;
/// `scaling` names the unit they are in (SAE J1979, appendix E).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct TestResult {
    /// Two hex digits.
    pub test: String,
    pub scaling: String,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    /// `null` when nobody can say, for `reason`.
    pub passed: Option<bool>,
    pub reason: Option<&'static str>,
}

/// Whether a test was passed, or why that is not known.
fn verdict(scaling: u8, value: i32, min: i32, max: i32) -> Result<bool, &'static str> {
    match scaling {
        _ if (value, min, max) == (0, 0, 0) => Err("the test has not run"),
        0x00 | 0xFF => {
            Err("the standard gives this scaling no meaning, so nobody knows what the numbers are")
        }
        _ if min > max => Err("the lower limit is above the upper one, so one of them is wrong"),
        _ => Ok((min..=max).contains(&value)),
    }
}

/// The data of one reply to service 06, from the monitor on: records of nine bytes, each with the
/// monitor again.
pub fn test_results(monitor: u8, data: &[u8]) -> Result<Vec<TestResult>, ElmError> {
    let (records, rest) = data.as_chunks::<9>();
    if records.is_empty() || !rest.is_empty() {
        return Err(ElmError::Truncated);
    }
    let one = |record: &[u8; 9]| {
        let [
            about,
            test,
            scaling,
            value,
            value_low,
            min,
            min_low,
            max,
            max_low,
        ] = *record;
        if about != monitor {
            return Err(ElmError::Garbled);
        }
        // From 80 on the numbers have a sign.
        let number = |high, low| match scaling >= 0x80 {
            true => i32::from(i16::from_be_bytes([high, low])),
            false => i32::from(u16::from_be_bytes([high, low])),
        };
        let (value, min, max) = (
            number(value, value_low),
            number(min, min_low),
            number(max, max_low),
        );
        let verdict = verdict(scaling, value, min, max);
        Ok(TestResult {
            test: hex(&[test]),
            scaling: hex(&[scaling]),
            value,
            min,
            max,
            passed: verdict.ok(),
            reason: verdict.err(),
        })
    };
    records.iter().map(one).collect()
}

/// How the items of one kind of vehicle information are written.
#[derive(Clone, Copy)]
enum Written {
    Text,
    /// Text in which every space counts: two calibrations may differ in nothing else.
    Exact,
    Digits,
    /// Counters of two bytes.
    Counts,
}

/// The name, the bytes of one item, and how it is written.
fn kind_of(kind: u8) -> Option<(&'static str, usize, Written)> {
    Some(match kind {
        VEHICLE_NUMBER => ("vehicle number (VIN)", 17, Written::Text),
        0x04 => ("calibration", 16, Written::Exact),
        0x06 => ("calibration checksum", 4, Written::Digits),
        0x08 | 0x0B => ("how often the self-tests ran", 2, Written::Counts),
        0x0A => ("name of the control unit", 20, Written::Text),
        0x0D => ("engine serial number", 17, Written::Text),
        _ => return None,
    })
}

/// Letters as a car sends them.
fn letters(bytes: &[u8]) -> String {
    let shown = |&b: &u8| match b {
        b' '..=b'~' => char::from(b),
        _ => ' ',
    };
    bytes.iter().map(shown).collect()
}

/// The kind of vehicle information that says whose car it is.
pub const VEHICLE_NUMBER: u8 = 0x02;

/// Whether this is the data of a vehicle number: one item, made of 17 of the letters and digits that such
/// numbers have (ISO 3779).
pub fn is_vehicle_number(data: &[u8]) -> bool {
    let fits = |b: &u8| matches!(b, b'0'..=b'9' | b'A'..=b'Z') && !b"IOQ".contains(b);
    matches!(data, [1, number @ ..] if number.len() == 17 && number.iter().all(fits))
}

/// The name and the items of one kind of vehicle information, from the data of a reply to service 09: a
/// count, and that many items. `None` for a kind argamak does not know.
pub fn info(kind: u8, data: &[u8]) -> Result<Option<(&'static str, Vec<String>)>, ElmError> {
    let Some((name, length, written)) = kind_of(kind) else {
        return Ok(None);
    };
    let (&count, items) = data.split_first().ok_or(ElmError::Truncated)?;
    let wanted = usize::from(count).saturating_mul(length);
    match items.len().cmp(&wanted) {
        std::cmp::Ordering::Less => return Err(ElmError::Truncated),
        std::cmp::Ordering::Greater => return Err(ElmError::Garbled),
        std::cmp::Ordering::Equal => {}
    }
    let item = |bytes: &[u8]| match written {
        // Without what fills the rest.
        Written::Text => {
            let text = letters(bytes);
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        Written::Exact => {
            let end = bytes.iter().rposition(|byte| *byte != 0);
            letters(end.and_then(|end| bytes.get(..=end)).unwrap_or_default())
        }
        Written::Digits => hex(bytes).replace(' ', ""),
        Written::Counts => bytes
            .iter()
            .fold(0_u32, |sum, byte| sum << 8 | u32::from(*byte))
            .to_string(),
    };
    Ok(Some((name, items.chunks(length).map(item).collect())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warning_light_and_the_self_tests() {
        let found = readiness(&[0x82, 0x27, 0x61, 0x20]).unwrap();
        assert!(found.lamp_on && found.codes == 2 && found.ignition == "spark");
        let monitors: Vec<(&str, bool)> = found
            .monitors
            .iter()
            .map(|one| (one.name, one.complete))
            .collect();
        assert_eq!(
            monitors,
            [
                ("misfire", true),
                ("fuel system", false),
                ("components", true),
                ("catalyst", true),
                ("oxygen sensor", false),
                ("oxygen sensor heater", true),
            ]
        );
        let diesel = readiness(&[0x00, 0x0C, 0x0F, 0x08]).unwrap();
        assert!(!diesel.lamp_on && diesel.ignition == "compression");
        // The two places without a meaning are left out.
        assert_eq!(diesel.monitors.len(), 4);
        assert_eq!(readiness(&[0, 0, 0]), Err(ElmError::Truncated));
        assert_eq!(readiness(&[0; 5]), Err(ElmError::Garbled));
    }

    #[test]
    fn one_place_stands_for_the_exhaust_gas_and_for_the_valves() {
        for (kind, open) in [(0x07, 0x80), (0x0F, 0x00)] {
            let found = readiness(&[0x00, kind, 0x80, open]).unwrap();
            let last = found.monitors.last().unwrap();
            assert_eq!(
                last.name,
                "exhaust gas recirculation and/or variable valve timing"
            );
            assert_eq!(last.complete, open == 0);
        }
    }

    #[test]
    fn no_code_means_that_no_frame_was_kept() {
        assert_eq!(code_of_frame(&[0x01, 0x71]), Ok(Some("P0171".into())));
        assert_eq!(code_of_frame(&[0, 0]), Ok(None));
        assert_eq!(code_of_frame(&[1]), Err(ElmError::Truncated));
        assert_eq!(code_of_frame(&[1, 2, 3]), Err(ElmError::Garbled));
    }

    #[test]
    fn a_test_is_passed_between_its_limits() {
        let data = [
            0x01, 0x81, 0x0A, 0x0B, 0xB0, 0x00, 0x00, 0x0F, 0xA0, // 2992 of 0 to 4000
            0x01, 0x82, 0x8A, 0xFF, 0xF6, 0xFF, 0xF8, 0x00, 0x08, // -10 of -8 to 8
        ];
        let found = test_results(0x01, &data).unwrap();
        assert!(found[0].passed == Some(true) && found[0].value == 2992 && found[0].max == 4000);
        assert!(found[1].passed == Some(false) && found[1].value == -10 && found[1].min == -8);
        assert_eq!(found[1].test, "82");
        // All zeros is what a test gives that has not run yet.
        let idle = test_results(0x01, &[0x01, 0x81, 0x0A, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(idle[0].passed, None);
        assert_eq!(test_results(0x01, &data[..17]), Err(ElmError::Truncated));
        assert_eq!(test_results(0x01, &[]), Err(ElmError::Truncated));
        assert_eq!(test_results(0x02, &data), Err(ElmError::Garbled));
    }

    #[test]
    fn vehicle_information_is_as_long_as_its_count_says() {
        let vin = [&[1][..], b"TEST0000000000001"].concat();
        let vin = info(0x02, &vin).unwrap().unwrap();
        assert_eq!(vin.1, ["TEST0000000000001"]);
        let name = [&[1][..], b"ECM\0-EngineControl\0\0"].concat();
        assert_eq!(
            info(0x0A, &name).unwrap().unwrap().1,
            ["ECM -EngineControl"]
        );
        let sums = [2, 0x1A, 0x2B, 0x3C, 0x4D, 0, 0, 0, 1];
        assert_eq!(
            info(0x06, &sums).unwrap().unwrap().1,
            ["1A2B3C4D", "00000001"]
        );
        assert_eq!(
            info(0x08, &[2, 1, 0, 0, 7]).unwrap().unwrap().1,
            ["256", "7"]
        );
        assert_eq!(info(0x06, &sums[..8]), Err(ElmError::Truncated));
        assert_eq!(info(0x06, &[1, 0, 0, 0, 0, 0]), Err(ElmError::Garbled));
        assert_eq!(info(0x02, &[]), Err(ElmError::Truncated));
        assert_eq!(info(0x55, &[1, 2]), Ok(None));
    }
}
