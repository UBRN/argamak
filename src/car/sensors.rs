//! The live values of standard OBD-II (SAE J1979, service 01): their numbers, formulas and ranges.

use super::error::ElmError;

/// Bytes of data the standard gives a mode 01 parameter, for those used here.
pub(super) fn data_length(pid: u8) -> Option<usize> {
    // The support bitmaps and the two parameters that state wider ranges.
    if pid.is_multiple_of(0x20) || matches!(pid, 0x4F | 0x50) {
        return Some(4);
    }
    SENSORS
        .iter()
        .find(|s| s.pid == pid)
        .map(|s| s.formula.length())
}

pub struct Sensor {
    pub name: &'static str,
    pub pid: u8,
    pub unit: &'static str,
    formula: Formula,
}

/// How many bytes a value has, and what they mean.
#[derive(Clone, Copy)]
enum Formula {
    Byte(fn(f64) -> f64),
    /// Two bytes, the high one first.
    Word(fn(f64) -> f64),
}

use Formula::{Byte, Word};

impl Formula {
    fn length(self) -> usize {
        match self {
            Byte(_) => 1,
            Word(_) => 2,
        }
    }
}

fn percent(x: f64) -> f64 {
    x * 100.0 / 255.0
}

fn trim(x: f64) -> f64 {
    (x - 128.0) * 100.0 / 128.0
}

fn plain(x: f64) -> f64 {
    x
}

fn celsius(x: f64) -> f64 {
    x - 40.0
}

const fn s(name: &'static str, pid: u8, unit: &'static str, formula: Formula) -> Sensor {
    Sensor {
        name,
        pid,
        unit,
        formula,
    }
}

/// Standard mode 01 parameters (SAE J1979).
pub const SENSORS: &[Sensor] = &[
    s("rpm", 0x0C, "rpm", Word(|x| x / 4.0)),
    s("coolant_temp", 0x05, "degC", Byte(celsius)),
    s("engine_load", 0x04, "%", Byte(percent)),
    s("short_fuel_trim_b1", 0x06, "%", Byte(trim)),
    s("long_fuel_trim_b1", 0x07, "%", Byte(trim)),
    s("intake_map", 0x0B, "kPa", Byte(plain)),
    s("intake_air_temp", 0x0F, "degC", Byte(celsius)),
    s("timing_advance", 0x0E, "deg", Byte(|x| x / 2.0 - 64.0)),
    s("vehicle_speed", 0x0D, "km/h", Byte(plain)),
    s("maf", 0x10, "g/s", Word(|x| x / 100.0)),
    s("control_module_voltage", 0x42, "V", Word(|x| x / 1000.0)),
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
        let (x, highest, formula) = match (self.formula, data) {
            (Byte(formula), [byte]) => (f64::from(*byte), 255.0, formula),
            (Word(formula), [high, low]) => (
                f64::from(u16::from_be_bytes([*high, *low])),
                65535.0,
                formula,
            ),
            _ if data.len() < self.formula.length() => return Err(ElmError::Truncated),
            _ => return Err(ElmError::Garbled),
        };
        // The range byte is the full scale divided by 10, in the value's unit.
        let full = f64::from(range) * 10.0;
        Ok(match self.range_parameter() {
            Some(_) if range != 0 => x * full / highest,
            _ => formula(x),
        })
    }
}

pub fn sensor(name: &str) -> Option<&'static Sensor> {
    SENSORS.iter().find(|s| s.name == name)
}

/// Whether `pid` is marked in the support bitmap that starts after `base`.
pub fn bitmap_has(base: u8, bitmap: [u8; 4], pid: u8) -> bool {
    match pid.checked_sub(base) {
        // The first parameter is the highest bit.
        Some(offset @ 1..=32) => u32::from_be_bytes(bitmap).rotate_left(u32::from(offset)) & 1 == 1,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
