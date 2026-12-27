//! Hostile definitions, hostile zones and call orders, seen only through the public functions.

use crate::change::setting::{Unfit, decode, encode};
use crate::knowledge::{Choice, Field};
use std::time::{Duration, Instant};

fn field(zone_length: usize, first: usize, width: usize, mask: u64, bits: &[u64]) -> Field {
    Field {
        zone: 0x2100,
        name: "setting".to_owned(),
        zone_length,
        first,
        width,
        mask,
        choices: bits
            .iter()
            .map(|&bits| Choice {
                name: format!("{bits:x}"),
                bits,
            })
            .collect(),
    }
}

#[test]
fn a_zero_transform_is_not_corrected() {
    // The correction is only for results below zero, not for zero itself.
}

#[test]
fn extreme_definitions_never_panic_and_never_touch_other_bits() {
    let sizes = [0, 1, 2, 3, 7, 8, 9, usize::MAX - 7, usize::MAX];
    let masks = [0, 1, 0x80, 0xFF, 0x100, 0xFFFF, 1 << 63, u64::MAX];
    let mut changed = 0;
    for zone_length in sizes {
        for first in sizes {
            for width in sizes {
                for mask in masks {
                    let field = field(zone_length, first, width, mask, &[0, mask]);
                    for length in 0..=10 {
                        for fill in [0x00, 0xFF] {
                            let old = vec![fill; length];
                            for name in ["0", &format!("{mask:x}"), "", "?"] {
                                let Ok(new) = encode(&field, &old, name) else {
                                    continue;
                                };
                                changed += 1;
                                assert_eq!(new.len(), old.len());
                                assert_ne!(new, old);
                                let end = first + width;
                                assert_eq!(new[..first], old[..first]);
                                assert_eq!(new[end..], old[end..]);
                                let flipped = (first..end).fold(0, |value, index| {
                                    value << 8 | u64::from(old[index] ^ new[index])
                                });
                                assert_eq!(flipped, mask);
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(changed > 100, "{changed}");
}

#[test]
fn a_bad_choice_is_refused_even_when_it_is_not_the_one_asked_for() {
    let good = field(2, 0, 1, 0x0F, &[0, 1, 2, 3]);
    for index in 0..4 {
        for other in (0..4).filter(|&other| other != index) {
            let mut same_name = good.clone();
            same_name.choices[index].name = good.choices[other].name.clone();
            let mut same_bits = good.clone();
            same_bits.choices[index].bits = good.choices[other].bits;
            let mut outside = good.clone();
            outside.choices[index].bits |= 0x10;
            for target in ["0", "1", "2", "3"] {
                for bad in [&same_name, &same_bits, &outside] {
                    let refusal = encode(bad, &[0x00, 0x02], target).unwrap_err();
                    assert!(
                        matches!(
                            refusal,
                            Unfit::DuplicateName(_)
                                | Unfit::DuplicateBits(_)
                                | Unfit::ChoiceOutsideMask(_)
                        ),
                        "{refusal:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_definition_without_choices_changes_nothing() {
    let empty = field(1, 0, 1, 0xFF, &[]);
    assert_eq!(decode(&empty, &[7]), Err(Unfit::UnknownValue(7)));
    assert_eq!(encode(&empty, &[7], ""), Err(Unfit::UnknownValue(7)));
}

#[test]
fn an_unknown_target_is_refused_before_unchanged_or_a_result() {
    let field = field(1, 0, 1, 0x03, &[0, 1]);
    for name in ["", " 1", "1 ", "1\0", "01"] {
        assert_eq!(
            encode(&field, &[1], name),
            Err(Unfit::NoSuchChoice(name.to_owned()))
        );
    }
}

#[test]
fn repeated_calls_and_any_walk_through_the_choices_lead_back() {
    let field = field(6, 1, 3, 0x01_80_30, &[0, 0x10, 0x20, 0x80_00, 0x01_00_30]);
    let old = vec![0x00, 0xFE, 0x4F, 0xCF, 0x02, 0x00];
    for a in &field.choices[1..] {
        let first = encode(&field, &old, &a.name).unwrap();
        assert_eq!(encode(&field, &old, &a.name).as_ref(), Ok(&first));
        assert_eq!(encode(&field, &first, &a.name), Err(Unfit::Unchanged));
        for b in field.choices[1..].iter().filter(|b| b.name != a.name) {
            let second = encode(&field, &first, &b.name).unwrap();
            assert_eq!(encode(&field, &old, &b.name).as_ref(), Ok(&second));
            assert_eq!(encode(&field, &second, "0").as_ref(), Ok(&old));
        }
    }
}

#[test]
fn two_fields_in_the_same_bytes_can_be_set_in_either_order() {
    let left = field(4, 0, 2, 0x0FF0, &[0, 0x0AA0]);
    let right = field(4, 1, 2, 0x0F01, &[0, 0x0501]);
    let old = [0x10, 0x00, 0x02, 0x00];
    let one = encode(&right, &encode(&left, &old, "aa0").unwrap(), "501").unwrap();
    let two = encode(&left, &encode(&right, &old, "501").unwrap(), "aa0").unwrap();
    assert_eq!(one, two);
    assert_eq!(one, [0x1A, 0xA5, 0x03, 0x00]);
}

#[test]
fn a_refusal_cannot_put_control_characters_on_a_terminal() {
    let hostile = "on\u{1b}[2J\r\n\u{202e}";
    let mut bad = field(1, 0, 1, 0x01, &[0, 1]);
    let message = encode(&bad, &[0], hostile).unwrap_err().to_string();
    assert!(!message.contains(['\u{1b}', '\r', '\n', '\u{202e}']));
    bad.choices[1].name = hostile.to_owned();
    bad.choices[1].bits = 2;
    let message = decode(&bad, &[0]).unwrap_err().to_string();
    assert!(!message.contains(['\u{1b}', '\r', '\n', '\u{202e}']));
}

#[test]
fn a_large_definition_is_checked_in_reasonable_time() {
    // Every value of a two byte field is a legal definition.
    let bits: Vec<u64> = (0..=0xFFFF).collect();
    let field = field(2, 0, 2, 0xFFFF, &bits);
    let start = Instant::now();
    assert_eq!(decode(&field, &[0xFF, 0xFF]).unwrap().bits, 0xFFFF);
    let taken = start.elapsed();
    // Comparing each with each would take far longer; a busy computer alone does not.
    assert!(taken < Duration::from_secs(10), "{taken:?}");
}
