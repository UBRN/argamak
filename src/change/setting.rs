//! Reads and sets exactly one setting inside the bytes of a zone. No other bit is touched, and the
//! way back is always the exact old bytes.

use crate::knowledge::{Choice, Field};
use std::collections::BTreeSet;
use std::ops::Range;

/// Why a value is not decoded or a change is not made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("the field is {0} bytes wide, only 1 to 8 are supported")]
    Width(usize),
    #[error("the field does not fit in a zone of {zone_length} bytes")]
    OutsideZone { zone_length: usize },
    #[error("the field has an empty mask")]
    EmptyMask,
    #[error("the mask {mask:#x} does not fit in {width} bytes")]
    MaskTooWide { mask: u64, width: usize },
    #[error("the choice {0:?} has bits outside the mask")]
    ChoiceOutsideMask(String),
    #[error("two choices are named {0:?}")]
    DuplicateName(String),
    #[error("the choice {0:?} has the same bits as an earlier one")]
    DuplicateBits(String),
    #[error("the zone is {actual} bytes long, the definition is for {expected}")]
    Length { expected: usize, actual: usize },
    #[error("the current value {0:#x} is not a known choice")]
    UnknownValue(u64),
    #[error("there is no choice named {0:?}")]
    NoSuchChoice(String),
    #[error("the zone already holds this choice")]
    Unchanged,
    #[error("the current value cannot be rebuilt byte for byte")]
    NotReversible,
    #[error("bits outside the field would change")]
    ChangesOtherBits,
}

/// The choice that `bytes`, a whole zone, holds for `field`.
pub fn decode<'a>(field: &'a Field, bytes: &[u8]) -> Result<&'a Choice, Unfit> {
    check_field(field)?;
    if bytes.len() != field.zone_length {
        return Err(Unfit::Length {
            expected: field.zone_length,
            actual: bytes.len(),
        });
    }
    let bits = value(field, bytes) & field.mask;
    field
        .choices
        .iter()
        .find(|choice| choice.bits == bits)
        .ok_or(Unfit::UnknownValue(bits))
}

/// The whole zone with `field` set to `choice_name`: same length as `old`, and no bit changed
/// outside the field's mask. Refused when `old` does not decode or already holds that choice.
pub fn encode(field: &Field, old: &[u8], choice_name: &str) -> Result<Vec<u8>, Unfit> {
    let current = decode(field, old)?;
    let wanted = field
        .choices
        .iter()
        .find(|choice| choice.name == choice_name)
        .ok_or_else(|| Unfit::NoSuchChoice(choice_name.to_owned()))?;
    let rebuilt = with_bits(field, old, current.bits);
    let new = with_bits(field, old, wanted.bits);
    check_result(field, old, &rebuilt, &new)?;
    Ok(new)
}

/// Whether the definition itself is usable, whatever the zone holds.
fn check_field(field: &Field) -> Result<(), Unfit> {
    let (width, mask) = (field.width, field.mask);
    if !(1..=8).contains(&width) {
        return Err(Unfit::Width(width));
    }
    if field
        .first
        .checked_add(width)
        .is_none_or(|end| end > field.zone_length)
    {
        return Err(Unfit::OutsideZone {
            zone_length: field.zone_length,
        });
    }
    if mask == 0 {
        return Err(Unfit::EmptyMask);
    }
    // A shift by all 64 bits gives nothing, and then nothing is left over either.
    let bits = u32::try_from(width).unwrap_or(u32::MAX).saturating_mul(8);
    if mask.checked_shr(bits).is_some_and(|beyond| beyond != 0) {
        return Err(Unfit::MaskTooWide { mask, width });
    }
    // Sets, not a scan of the earlier choices: definitions come from outside files and every
    // decode checks them.
    let (mut names, mut values) = (BTreeSet::new(), BTreeSet::new());
    for choice in &field.choices {
        if choice.bits & !mask != 0 {
            return Err(Unfit::ChoiceOutsideMask(choice.name.clone()));
        }
        if !names.insert(choice.name.as_str()) {
            return Err(Unfit::DuplicateName(choice.name.clone()));
        }
        if !values.insert(choice.bits) {
            return Err(Unfit::DuplicateBits(choice.name.clone()));
        }
    }
    Ok(())
}

/// Where the field's bytes are in its zone.
fn span(field: &Field) -> Range<usize> {
    field.first..field.first.saturating_add(field.width)
}

/// The field's bytes as one big endian number. The caller has checked field and length.
fn value(field: &Field, bytes: &[u8]) -> u64 {
    let bytes = bytes.get(span(field)).unwrap_or_default();
    bytes
        .iter()
        .fold(0, |value, &byte| value << 8 | u64::from(byte))
}

fn with_bits(field: &Field, old: &[u8], bits: u64) -> Vec<u8> {
    let value = value(field, old) & !field.mask | bits;
    let mut new = old.to_vec();
    let place = new.get_mut(span(field)).unwrap_or_default();
    // From the last byte on, because the number has eight bytes and the field may have fewer.
    for (byte, wanted) in place.iter_mut().rev().zip(value.to_le_bytes()) {
        *byte = wanted;
    }
    new
}

/// The last comparison before bytes leave this module, independent of how they were built.
/// `rebuilt` is the old choice encoded again.
fn check_result(field: &Field, old: &[u8], rebuilt: &[u8], new: &[u8]) -> Result<(), Unfit> {
    if rebuilt != old {
        return Err(Unfit::NotReversible);
    }
    if new == old {
        return Err(Unfit::Unchanged);
    }
    let span = span(field);
    let mut pairs = old.iter().zip(new).enumerate();
    let same_outside = new.len() == old.len()
        && pairs.all(|(index, (old, new))| span.contains(&index) || new == old);
    if !same_outside || (value(field, old) ^ value(field, new)) & !field.mask != 0 {
        return Err(Unfit::ChangesOtherBits);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(
        zone_length: usize,
        first: usize,
        width: usize,
        mask: u64,
        choices: &[(&str, u64)],
    ) -> Field {
        Field {
            zone: 0x1234,
            name: "setting".to_owned(),
            zone_length,
            first,
            width,
            mask,
            choices: choices
                .iter()
                .map(|&(name, bits)| Choice {
                    name: name.to_owned(),
                    bits,
                })
                .collect(),
        }
    }

    /// Bit 0 of the second byte of a three byte zone.
    fn switch() -> Field {
        field(3, 1, 1, 0x01, &[("off", 0x00), ("on", 0x01)])
    }

    fn assert_refused(field: &Field, bytes: &[u8], expected: Unfit) {
        assert_eq!(decode(field, bytes), Err(expected.clone()), "decode");
        assert_eq!(encode(field, bytes, "on"), Err(expected), "encode");
    }

    #[test]
    fn sets_only_the_masked_bits_big_endian() {
        let field = field(4, 1, 2, 0x0180, &[("a", 0x0000), ("b", 0x0180)]);
        let new = encode(&field, &[0x11, 0xFE, 0x7F, 0x22], "b").unwrap();
        assert_eq!(new, [0x11, 0xFF, 0xFF, 0x22]);
        assert_eq!(decode(&field, &new).unwrap().name, "b");
    }

    #[test]
    fn keeps_leading_zero_bytes_and_unselected_neighbours() {
        let field = field(5, 3, 1, 0x0F, &[("a", 0x00), ("b", 0x05)]);
        let new = encode(&field, &[0x00, 0x00, 0x02, 0x00, 0x00], "b").unwrap();
        assert_eq!(new, [0x00, 0x00, 0x02, 0x05, 0x00]);
    }

    #[test]
    fn uses_all_eight_bytes_of_the_widest_field() {
        let top = 1 << 63;
        let field = field(8, 0, 8, top, &[("off", 0), ("on", top)]);
        let new = encode(&field, &[0, 1, 2, 3, 4, 5, 6, 7], "on").unwrap();
        assert_eq!(new, [0x80, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn refuses_a_zone_of_another_length() {
        for bytes in [&[][..], &[0, 0], &[0, 0, 0, 0]] {
            let expected = Unfit::Length {
                expected: 3,
                actual: bytes.len(),
            };
            assert_refused(&switch(), bytes, expected);
        }
    }

    #[test]
    fn refuses_an_unsupported_width() {
        for width in [0, 9, usize::MAX] {
            let field = Field { width, ..switch() };
            assert_refused(&field, &[0; 3], Unfit::Width(width));
        }
    }

    #[test]
    fn refuses_a_field_outside_the_zone() {
        for (first, width) in [(3, 1), (2, 2), (usize::MAX, 1)] {
            let field = Field {
                first,
                width,
                ..switch()
            };
            assert_refused(&field, &[0; 3], Unfit::OutsideZone { zone_length: 3 });
        }
    }

    #[test]
    fn refuses_an_empty_mask() {
        let field = field(3, 1, 1, 0, &[("on", 0)]);
        assert_refused(&field, &[0; 3], Unfit::EmptyMask);
    }

    #[test]
    fn refuses_a_mask_wider_than_the_field() {
        let field = Field {
            mask: 0x101,
            ..switch()
        };
        let expected = Unfit::MaskTooWide {
            mask: 0x101,
            width: 1,
        };
        assert_refused(&field, &[0; 3], expected);
    }

    #[test]
    fn refuses_a_choice_outside_the_mask() {
        let field = field(3, 1, 1, 0x01, &[("off", 0), ("on", 1), ("bad", 3)]);
        assert_refused(&field, &[0; 3], Unfit::ChoiceOutsideMask("bad".into()));
    }

    #[test]
    fn refuses_two_choices_with_one_name() {
        let field = field(3, 1, 1, 0x03, &[("off", 0), ("on", 1), ("on", 2)]);
        assert_refused(&field, &[0; 3], Unfit::DuplicateName("on".into()));
    }

    #[test]
    fn refuses_two_choices_with_the_same_bits() {
        let field = field(3, 1, 1, 0x01, &[("off", 0), ("on", 1), ("auto", 1)]);
        assert_refused(&field, &[0; 3], Unfit::DuplicateBits("auto".into()));
    }

    #[test]
    fn refuses_an_old_value_that_is_no_known_choice() {
        let field = field(3, 1, 1, 0x03, &[("off", 0), ("on", 1)]);
        assert_refused(&field, &[0, 0xFE, 0], Unfit::UnknownValue(2));
    }

    #[test]
    fn refuses_a_choice_that_does_not_exist() {
        let expected = Unfit::NoSuchChoice("On".into());
        assert_eq!(encode(&switch(), &[0; 3], "On"), Err(expected));
    }

    #[test]
    fn refuses_a_change_to_the_value_already_held() {
        assert_eq!(
            encode(&switch(), &[0, 0x03, 0], "on"),
            Err(Unfit::Unchanged)
        );
    }

    #[test]
    fn refuses_a_result_that_does_not_pass_the_byte_comparison() {
        let field = switch();
        let old = [0x00, 0x02, 0x00];
        let good = [0x00, 0x03, 0x00];
        let check = |rebuilt: &[u8], new: &[u8]| check_result(&field, &old, rebuilt, new);
        assert_eq!(check(&old, &good), Ok(()));
        assert_eq!(check(&[0, 0, 0], &good), Err(Unfit::NotReversible));
        assert_eq!(check(&old[1..], &good), Err(Unfit::NotReversible));
        assert_eq!(check(&old, &old), Err(Unfit::Unchanged));
        let others: [&[u8]; 6] = [
            &[0x01, 0x03, 0x00],
            &[0x00, 0x03, 0x01],
            &[0x00, 0x01, 0x00],
            &[0x03, 0x00],
            &[0x00, 0x03],
            &[0x00, 0x03, 0x00, 0x00],
        ];
        for new in others {
            assert_eq!(check(&old, new), Err(Unfit::ChangesOtherBits), "{new:?}");
        }
    }

    /// Fixed seed, so every run covers the same cases.
    struct Generator(u64);

    impl Generator {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// The expected zone, built one bit at a time.
    fn set_bit_by_bit(field: &Field, old: &[u8], bits: u64) -> Vec<u8> {
        let mut new = old.to_vec();
        for bit in 0..field.width * 8 {
            if field.mask >> bit & 1 == 1 {
                let byte = &mut new[field.first + field.width - 1 - bit / 8];
                *byte &= !(1 << (bit % 8));
                *byte |= ((bits >> bit & 1) as u8) << (bit % 8);
            }
        }
        new
    }

    fn check_change(field: &Field, old: &[u8]) {
        let (from, to) = (&field.choices[0], &field.choices[1]);
        assert_eq!(decode(field, old), Ok(from));
        assert_eq!(encode(field, old, &from.name), Err(Unfit::Unchanged));
        let new = encode(field, old, &to.name).unwrap();
        assert_eq!(new, set_bit_by_bit(field, old, to.bits), "{:x}", field.mask);
        assert_eq!(decode(field, &new), Ok(to));
        assert_eq!(encode(field, &new, &from.name).as_deref(), Ok(old));
    }

    #[test]
    fn every_mask_old_byte_and_target_of_one_byte() {
        let check_mask = |mask: u64| {
            for old_byte in 0..=0xFF_u8 {
                let from = u64::from(old_byte) & mask;
                for to in (0..=mask).filter(|to| to & !mask == 0 && *to != from) {
                    let field = field(3, 1, 1, mask, &[("from", from), ("to", to)]);
                    check_change(&field, &[0x00, old_byte, 0x02]);
                }
            }
        };
        // More than a million changes, so the processors share the masks.
        std::thread::scope(|all| {
            for start in 1..=8 {
                all.spawn(move || (start..=0xFF).step_by(8).for_each(check_mask));
            }
        });
    }

    #[test]
    fn every_width_and_offset_with_many_masks() {
        let mut generator = Generator(0x9E37_79B9_7F4A_7C15);
        for width in 1..=8 {
            let all = u64::MAX >> (64 - 8 * width);
            let single_bits = (0..8 * width).map(|bit| 1 << bit);
            let mut masks: Vec<u64> = single_bits.chain([all]).collect();
            masks.extend((0..200).map(|_| generator.next() & all).filter(|&m| m != 0));
            for zone_length in width..=width + 4 {
                for first in 0..=zone_length - width {
                    for &mask in &masks {
                        let old: Vec<u8> = (0..zone_length)
                            .map(|_| match generator.next() % 4 {
                                0 => 0x00,
                                1 => 0xFF,
                                _ => generator.next() as u8,
                            })
                            .collect();
                        let from = old[first..first + width]
                            .iter()
                            .fold(0, |value, &byte| value << 8 | u64::from(byte))
                            & mask;
                        let mut to = generator.next() & mask;
                        if to == from {
                            to ^= mask;
                        }
                        let choices = [("from", from), ("to", to)];
                        check_change(&field(zone_length, first, width, mask, &choices), &old);
                    }
                }
            }
        }
    }
}
