//! The live values of standard OBD-II (SAE J1979, service 01): their numbers, formulas and ranges.

use super::error::ElmError;

/// Bytes of data the standard gives a mode 01 parameter, for those used here.
pub(super) fn data_length(pid: u8) -> Option<usize> {
    // The support bitmaps and the two parameters that state wider ranges.
    if pid.is_multiple_of(0x20) || matches!(pid, 0x4F | 0x50) {
        return Some(4);
    }
    // The warning light with the self-tests, and the code of a freeze frame.
    match pid {
        0x01 => return Some(4),
        0x02 => return Some(2),
        _ => {}
    }
    value_of(pid).map(|s| s.formula.length())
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

fn catalyst(x: f64) -> f64 {
    x / 10.0 - 40.0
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

/// More of them, which only the full reading takes, from every car that has them.
const MORE: &[Sensor] = &[
    s("short_fuel_trim_b2", 0x08, "%", Byte(trim)),
    s("long_fuel_trim_b2", 0x09, "%", Byte(trim)),
    s("fuel_pressure", 0x0A, "kPa", Byte(|x| x * 3.0)),
    s("throttle_position", 0x11, "%", Byte(percent)),
    s("time_since_start", 0x1F, "s", Word(plain)),
    s("distance_with_warning_light", 0x21, "km", Word(plain)),
    s("fuel_rail_pressure", 0x23, "kPa", Word(|x| x * 10.0)),
    s("egr_commanded", 0x2C, "%", Byte(percent)),
    s("evap_purge_commanded", 0x2E, "%", Byte(percent)),
    s("fuel_level", 0x2F, "%", Byte(percent)),
    s("warm_ups_since_codes_cleared", 0x30, "", Byte(plain)),
    s("distance_since_codes_cleared", 0x31, "km", Word(plain)),
    s("barometric_pressure", 0x33, "kPa", Byte(plain)),
    s("catalyst_temp_b1s1", 0x3C, "degC", Word(catalyst)),
    s("catalyst_temp_b2s1", 0x3D, "degC", Word(catalyst)),
    s("catalyst_temp_b1s2", 0x3E, "degC", Word(catalyst)),
    s("catalyst_temp_b2s2", 0x3F, "degC", Word(catalyst)),
    s("absolute_load", 0x43, "%", Word(percent)),
    s("relative_throttle_position", 0x45, "%", Byte(percent)),
    s("ambient_air_temp", 0x46, "degC", Byte(celsius)),
    s("throttle_position_b", 0x47, "%", Byte(percent)),
    s("accelerator_position_d", 0x49, "%", Byte(percent)),
    s("accelerator_position_e", 0x4A, "%", Byte(percent)),
    s("throttle_commanded", 0x4C, "%", Byte(percent)),
    s("time_with_warning_light", 0x4D, "min", Word(plain)),
    s("time_since_codes_cleared", 0x4E, "min", Word(plain)),
    s("oil_temp", 0x5C, "degC", Byte(celsius)),
    s("fuel_rate", 0x5E, "L/h", Word(|x| x / 20.0)),
];

/// The value a parameter stands for, where argamak knows it.
pub fn value_of(pid: u8) -> Option<&'static Sensor> {
    SENSORS.iter().chain(MORE).find(|s| s.pid == pid)
}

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

    /// Formulas of SAE J1979, worked out by hand.
    #[test]
    fn formulas_of_the_full_reading() {
        let cases: [(u8, &[u8], f64); 11] = [
            (0x09, &[0x40], -50.0),
            (0x0A, &[0x64], 300.0),
            (0x11, &[0x33], 20.0),
            (0x1F, &[0x01, 0x2C], 300.0),
            (0x23, &[0x01, 0xF4], 5000.0),
            (0x2F, &[0xCC], 80.0),
            (0x31, &[0x03, 0xE8], 1000.0),
            (0x3C, &[0x11, 0x94], 410.0),
            (0x43, &[0x00, 0xFF], 100.0),
            (0x46, &[0x3C], 20.0),
            (0x5E, &[0x00, 0x14], 1.0),
        ];
        for (pid, data, value) in cases {
            let found = value_of(pid).unwrap_or_else(|| panic!("no value {pid:02X}"));
            assert_eq!(found.decode(data, 0), Ok(value), "{}", found.name);
        }
        let mut pids: Vec<u8> = SENSORS.iter().chain(MORE).map(|s| s.pid).collect();
        pids.sort();
        assert!(pids.windows(2).all(|two| two[0] < two[1]), "{pids:?}");
        // "live" keeps to its own list.
        assert!(sensor("fuel_level").is_none());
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
