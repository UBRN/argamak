//! A simulated control unit of the PSA kind. Zones are read with service 22. A new value is taken
//! with 2E, only in the extended session and only within five seconds after the right answer to a
//! security seed. Three wrong answers lock the unit, as on a car.

use crate::common::Instant;
use std::collections::BTreeMap;
use std::time::Duration;

/// How long the unit stays unlocked.
const UNLOCKED: Duration = Duration::from_secs(5);
const WRONG_ANSWERS: u8 = 3;

/// Refusals, by the code a unit gives.
const WRONG_LENGTH: u8 = 0x13;
const OUT_OF_RANGE: u8 = 0x31;
const LOCKED: u8 = 0x33;
const WRONG_ANSWER: u8 = 0x35;
const TOO_MANY_ANSWERS: u8 = 0x36;
const NOT_IN_THIS_SESSION: u8 = 0x7F;

/// Identification of the invented RCC: supplier 0003 in bytes 6-7 and software variant 00000434 in
/// bytes 19-22.
const RCC_F080: [u8; 22] = [
    0x99, 0x99, 0x99, 0x99, 0x80, 0x00, 0x03, 0x99, 0x99, 0x99, 0x99, 0x80, 0x00, 0x01, 0xFF, 0xFF,
    0x00, 0x01, 0x00, 0x00, 0x04, 0x34,
];
/// Bytes 1-5 are a part number that names a BSI2010_EV; the rest is invented.
const BODY_F080: [u8; 22] = [
    0x98, 0x09, 0x15, 0x48, 0x80, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98, 0x98,
    0x98, 0x98, 0x98, 0x98, 0x98, 0x98,
];

/// The supply voltage, a zone that is another one at every look.
const SUPPLY_VOLTAGE: u16 = 0xDA44;

pub(super) enum Reply {
    Now(Vec<u8>),
    /// After "response pending".
    Later(Vec<u8>),
    Never,
}

pub(super) struct PsaUnit {
    pub name: &'static str,
    /// The secret of this kind of unit, from which the right answer to a seed follows.
    key: u16,
    zones: BTreeMap<u16, Vec<u8>>,
    /// The zones that take a new value.
    settings: &'static [u16],
    codes: &'static [[u8; 4]],
    extended: bool,
    seeds: u32,
    seed: Option<[u8; 4]>,
    wrong_answers: u8,
    unlocked: Option<Instant>,
    written: Option<(u16, Vec<u8>)>,
}

/// The invented zones A001 to B004 match the definitions in tests/fixtures. The others have the
/// numbers and lengths of a real body computer and invented values.
pub(super) fn body_computer() -> PsaUnit {
    let zones: &[(u16, &[u8])] = &[
        (0x2304, &[0x01]),
        (0x230E, &[0x01]),
        (0x231A, &[0x00]),
        (0x2326, &[0x00]),
        (0x2327, &[0x00]),
        (0x2330, &[0x00]),
        (0x2344, &[0x01]),
        (0x234D, &[0x01]),
        (0x2350, &[0x99, 0x99]),
        (0x2353, &[0x00]),
        (0x237A, &[0x0A]),
        (0x239B, &[0x01]),
        (0x239C, &[0x00]),
        (0x23B4, &[0x00]),
        (0xA001, &[0x01]),
        (0xA002, &[0x02]),
        (0xA003, &[0x2D]),
        (0xA004, &[0x05, 0x01, 0x2C]),
        (
            0xA005,
            &[
                0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 0x01, 0x23, 0x45, 0x67,
            ],
        ),
        (0xB001, &[0x01]),
        (0xB002, &[0x07]),
        (0xD503, &[0x01]),
        (0xD528, &[0x01]),
        (SUPPLY_VOLTAGE, &[0x00, 0x7C]),
        (0xDBA2, &[0x00, 0x00, 0x30, 0x39]),
        (0xF080, &BODY_F080),
        (0xF18C, b"SIMSN000000042"),
        (0xF190, b"TEST0000000000001"),
    ];
    let settings = &[
        0x2304, 0x230E, 0x231A, 0x2326, 0x2327, 0x2330, 0x2344, 0x234D, 0x2350, 0x2353, 0x237A,
        0x239B, 0x239C, 0x23B4, 0xD503, 0xD528,
    ];
    PsaUnit::new("bsi", 0xB4E0, zones, settings, &[[0x90, 0x03, 0x55, 0x08]])
}

pub(super) fn multimedia() -> PsaUnit {
    let zones: &[(u16, &[u8])] = &[
        (0x211F, &[0x04]),
        (0x2124, &[0x80]),
        (0x212F, &[0x90]),
        (0xA001, &[0x01]),
        (0xA002, &[0x00]),
        (0xF080, &RCC_F080),
        (0xF18C, b"SIMRCC000000042"),
    ];
    PsaUnit::new("ivi", 0xF107, zones, &[0x211F, 0x2124, 0x212F], &[])
}

impl PsaUnit {
    fn new(
        name: &'static str,
        key: u16,
        zones: &[(u16, &[u8])],
        settings: &'static [u16],
        codes: &'static [[u8; 4]],
    ) -> PsaUnit {
        PsaUnit {
            name,
            key,
            zones: zones
                .iter()
                .map(|(id, data)| (*id, data.to_vec()))
                .collect(),
            settings,
            codes,
            extended: false,
            seeds: 0,
            seed: None,
            wrong_answers: 0,
            unlocked: None,
            written: None,
        }
    }

    /// A value from an earlier start. Only what the unit would take is believed.
    pub fn remember(&mut self, zone: u16, bytes: Vec<u8>) {
        if self.takes(zone, &bytes).is_ok() {
            self.zones.insert(zone, bytes);
        }
    }

    /// What the last request changed.
    pub fn take_written(&mut self) -> Option<(u16, Vec<u8>)> {
        self.written.take()
    }

    pub fn answer(&mut self, request: &[u8]) -> Reply {
        let id = |high: &u8, low: &u8| u16::from_be_bytes([*high, *low]);
        Reply::Now(match request {
            [0x10, session @ (0x01 | 0x03)] => {
                self.extended = *session == 0x03;
                (self.seed, self.unlocked) = (None, None);
                other(request)
            }
            [0x19, 0x02, _] => codes(self.codes),
            [0x22, high, low] => return self.read(request, id(high, low)),
            [0x27 | 0x2E, ..] if !self.extended => refusal(request, NOT_IN_THIS_SESSION),
            [0x27, 0x03] => self.give_seed(),
            [0x27, 0x04, answer @ ..] => self.check_answer(request, answer),
            [0x2E, high, low, data @ ..] => self.write(request, id(high, low), data),
            _ => other(request),
        })
    }

    fn read(&mut self, request: &[u8], zone: u16) -> Reply {
        if zone == 0xB004 {
            return Reply::Never;
        }
        if zone == 0xB001 && !self.extended {
            return Reply::Now(refusal(request, NOT_IN_THIS_SESSION));
        }
        let Some(data) = self.zones.get_mut(&zone) else {
            return Reply::Now(refusal(request, OUT_OF_RANGE));
        };
        if zone == SUPPLY_VOLTAGE {
            data.iter_mut().skip(1).for_each(|byte| *byte ^= 0x01);
        }
        let reply = self::zone(request, data);
        match zone {
            0xB002 => Reply::Later(reply),
            _ => Reply::Now(reply),
        }
    }

    fn give_seed(&mut self) -> Vec<u8> {
        if self.wrong_answers >= WRONG_ANSWERS {
            return refusal(&[0x27], TOO_MANY_ANSWERS);
        }
        // Another one each time, as on a car.
        self.seeds = self.seeds.wrapping_add(1);
        let seed = self.seeds.wrapping_mul(0x9E37_79B1).to_be_bytes();
        self.seed = Some(seed);
        [&[0x67, 0x03], &seed[..]].concat()
    }

    fn check_answer(&mut self, request: &[u8], answer: &[u8]) -> Vec<u8> {
        // A seed is good for one answer.
        let expected = self.seed.take().map(|seed| right_answer(seed, self.key));
        if expected.is_some_and(|expected| answer == expected) {
            self.wrong_answers = 0;
            self.unlocked = Some(Instant::now());
            return vec![0x67, 0x04];
        }
        self.wrong_answers = self.wrong_answers.saturating_add(1);
        refusal(request, WRONG_ANSWER)
    }

    fn write(&mut self, request: &[u8], zone: u16, data: &[u8]) -> Vec<u8> {
        if self.unlocked.is_none_or(|since| since.elapsed() > UNLOCKED) {
            return refusal(request, LOCKED);
        }
        if let Err(code) = self.takes(zone, data) {
            return refusal(request, code);
        }
        self.zones.insert(zone, data.to_vec());
        self.written = Some((zone, data.to_vec()));
        [&[0x6E], &zone.to_be_bytes()[..]].concat()
    }

    fn takes(&self, zone: u16, data: &[u8]) -> Result<(), u8> {
        match self.zones.get(&zone) {
            Some(held) if self.settings.contains(&zone) => match held.len() == data.len() {
                true => Ok(()),
                false => Err(WRONG_LENGTH),
            },
            _ => Err(OUT_OF_RANGE),
        }
    }
}

pub(super) fn refusal(request: &[u8], code: u8) -> Vec<u8> {
    vec![0x7F, request.first().copied().unwrap_or_default(), code]
}

/// The positive reply to a request for one zone.
pub(super) fn zone(request: &[u8], data: &[u8]) -> Vec<u8> {
    [&[0x62], request.get(1..).unwrap_or_default(), data].concat()
}

/// Reply to 19 02: all status bits are reported.
pub(super) fn codes(records: &[[u8; 4]]) -> Vec<u8> {
    [&[0x59, 0x02, 0xFF], records.as_flattened()].concat()
}

/// What every module does with a request it has no data for.
pub(super) fn other(request: &[u8]) -> Vec<u8> {
    match request {
        [0x10, session @ (0x01 | 0x03)] => vec![0x50, *session, 0x00, 0x32, 0x01, 0xF4],
        [0x22, ..] => refusal(request, OUT_OF_RANGE),
        _ => refusal(request, 0x11),
    }
}

/// The published PSA answer to a seed. Written apart from the one the program sends, and without
/// signed division, so that a mistake in either is seen.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "numbers of 16 bits in 64, divided by constants that are not zero"
)]
fn right_answer(seed: [u8; 4], key: u16) -> [u8; 4] {
    let mix = |x: u16, (a, b, c): (i64, i64, i64)| -> u16 {
        let size = i64::from((x as i16).unsigned_abs());
        let sign = if x >= 0x8000 { -1 } else { 1 };
        let raw = sign * (size % a * c - size / a * b);
        (if raw < 0 { raw + a * c + b } else { raw }) as u16
    };
    let (one, two) = ((0xB2, 0x3F, 0xAA), (0xB1, 0x02, 0xAB));
    let [s0, s1, s2, s3] = seed;
    let high = mix(key, one) | mix(u16::from_be_bytes([s0, s3]), two);
    let low = mix(u16::from_be_bytes([s1, s2]), one) | mix(high, two);
    let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(unit: &mut PsaUnit, request: &[u8]) -> Vec<u8> {
        match unit.answer(request) {
            Reply::Now(reply) => reply,
            _ => panic!("no plain reply"),
        }
    }

    fn unlock(unit: &mut PsaUnit) {
        now(unit, &[0x10, 0x03]);
        let seed = now(unit, &[0x27, 0x03]);
        let answer = right_answer(seed[2..].try_into().unwrap(), unit.key);
        assert_eq!(
            now(unit, &[&[0x27, 0x04], &answer[..]].concat()),
            [0x67, 0x04]
        );
    }

    const LIGHT_ON: [u8; 4] = [0x2E, 0x23, 0x27, 0x01];

    #[test]
    fn a_setting_is_taken_only_after_the_session_and_the_right_answer() {
        let mut unit = body_computer();
        assert_eq!(now(&mut unit, &[0x27, 0x03]), [0x7F, 0x27, 0x7F]);
        assert_eq!(now(&mut unit, &LIGHT_ON), [0x7F, 0x2E, 0x7F]);
        now(&mut unit, &[0x10, 0x03]);
        assert_eq!(now(&mut unit, &LIGHT_ON), [0x7F, 0x2E, 0x33]);
        unlock(&mut unit);
        assert_eq!(now(&mut unit, &LIGHT_ON), [0x6E, 0x23, 0x27]);
        assert_eq!(
            now(&mut unit, &[0x22, 0x23, 0x27]),
            [0x62, 0x23, 0x27, 0x01]
        );
        assert_eq!(unit.take_written(), Some((0x2327, vec![0x01])));
        // another length, a zone that is no setting, and a unit back in its default session
        assert_eq!(now(&mut unit, &[0x2E, 0x23, 0x27, 1, 1])[2], 0x13);
        assert_eq!(now(&mut unit, &[0x2E, 0xF1, 0x90, 1])[2], 0x31);
        now(&mut unit, &[0x10, 0x01]);
        now(&mut unit, &[0x10, 0x03]);
        assert_eq!(now(&mut unit, &LIGHT_ON)[2], 0x33);
        assert_eq!(unit.take_written(), None);
    }

    #[test]
    fn a_seed_is_new_each_time_and_wrong_answers_lock_the_unit() {
        let mut unit = body_computer();
        now(&mut unit, &[0x10, 0x03]);
        let first = now(&mut unit, &[0x27, 0x03]);
        assert_ne!(first, now(&mut unit, &[0x27, 0x03]));
        for _ in 0..3 {
            assert_eq!(
                now(&mut unit, &[0x27, 0x04, 0, 0, 0, 0]),
                [0x7F, 0x27, 0x35]
            );
            now(&mut unit, &[0x27, 0x03]);
        }
        assert_eq!(now(&mut unit, &[0x27, 0x03]), [0x7F, 0x27, 0x36]);
    }
}
