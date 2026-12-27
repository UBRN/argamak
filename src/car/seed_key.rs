//! The published PSA answer to a security seed. It is written from its definition; the constants and
//! the order of the rounds match `sandbox/uds_auth_algorithm.c` in prototux/PSA-RE (Apache-2.0).

/// `(a, b, c)` of the two rounds.
const FIRST: (i32, i32, i32) = (0xB2, 0x3F, 0xAA);
const SECOND: (i32, i32, i32) = (0xB1, 0x02, 0xAB);

/// The answer to a security access seed for a unit with the 16 bit coding key `key`.
pub fn answer(seed: [u8; 4], key: u16) -> [u8; 4] {
    let [s0, s1, s2, s3] = seed;
    let high = transform(key.to_be_bytes(), FIRST) | transform([s0, s3], SECOND);
    let low = transform([s1, s2], FIRST) | transform(high.to_be_bytes(), SECOND);
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    [a, b, c, d]
}

/// `x` is signed, and both `/` and `%` round toward zero, as they do in Rust. The result is
/// never negative and always below `0x8000`.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a and b are never zero, and a test goes through every x"
)]
fn transform(x: [u8; 2], (a, b, c): (i32, i32, i32)) -> u16 {
    let x = i32::from(i16::from_be_bytes(x));
    let mut r = (x % a) * c - (x / a) * b;
    if r < 0 {
        r += a * c + b;
    }
    r as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        // (coding key, seed, answer)
        let vectors: [(u16, u32, u32); 10] = [
            // Exchanges in public logs, where a real unit accepted the answer:
            // https://github.com/Barracuda09/PyPSADiag/issues/110 and /issues/62
            (0x7884, 0x46B9_DF00, 0x7BEF_3BFF),
            (0xBC93, 0xD8CF_6730, 0x3BF3_5FDB),
            (0xBC93, 0xED8C_5272, 0x1BB5_7B7F),
            (0xBC93, 0x5CFB_2305, 0x1BB7_0BF7),
            // From /issues/78. The unit refused it: the arithmetic holds, the key belongs to another unit.
            (0xFAFA, 0xB287_C2E3, 0x7DDD_33CB),
            // Calculated with the C function named above, for inputs at the edges of the signed range.
            (0x0000, 0xFF00_004F, 0x0002_0156),
            (0x1234, 0x89AB_CDEF, 0x1FFE_1FFD),
            (0x7FFF, 0x7F7F_FFFF, 0x5F61_7F27),
            (0x8000, 0x8080_0000, 0x6AFA_76EC),
            (0xFFFF, 0xFFFF_FFFF, 0x75DB_75CF),
        ];
        for (key, seed, expected) in vectors {
            let got = u32::from_be_bytes(answer(seed.to_be_bytes(), key));
            assert_eq!(
                got, expected,
                "key {key:04X} seed {seed:08X}: got {got:08X}"
            );
        }
    }

    #[test]
    fn divides_signed_values_toward_zero() {
        // -32768 = -184 * 178 - 16, so r = -16 * 170 + 184 * 63. Rounding down instead of
        // toward zero would give 39195.
        assert_eq!(transform([0x80, 0x00], FIRST), 8872);
        // -178 = -1 * 178 and -177 = -1 * 177, so only b is left, with its sign turned.
        assert_eq!(transform([0xFF, 0x4E], FIRST), 63);
        assert_eq!(transform([0xFF, 0x4F], SECOND), 2);
        // -1 = 0 * 178 - 1, so r = -170 and the correction 178 * 170 + 63 is added.
        assert_eq!(transform([0xFF, 0xFF], FIRST), 30153);
        // -32768 = -185 * 177 - 23, so r = -23 * 171 + 185 * 2 is negative: add 177 * 171 + 2.
        assert_eq!(transform([0x80, 0x00], SECOND), 26706);
    }

    #[test]
    fn every_input_stays_below_the_sign_bit() {
        for x in 0..=u16::MAX {
            for constants in [FIRST, SECOND] {
                let (a, b, c) = constants;
                let result = i32::from(transform(x.to_be_bytes(), constants));
                // Below the modulus and congruent to the raw value: at most the one correction.
                let signed = i32::from(x as i16);
                let modulus = a * c + b;
                let raw = (signed % a) * c - (signed / a) * b;
                assert_eq!((result - raw).rem_euclid(modulus), 0, "{x:04X}");
                assert!((0..modulus).contains(&result), "{x:04X}");
                assert!(result < 0x8000, "{x:04X}");
            }
        }
    }

    /// The transform on the magnitude of `x`, so no signed division is involved.
    fn reference(x: u16, (a, b, c): (i64, i64, i64)) -> u16 {
        let magnitude = i64::from((x as i16).unsigned_abs());
        let sign = if x >= 0x8000 { -1 } else { 1 };
        let raw = sign * (magnitude % a * c - magnitude / a * b);
        let result = if raw < 0 { raw + a * c + b } else { raw };
        u16::try_from(result).unwrap()
    }

    fn reference_answer(seed: u32, key: u16) -> u32 {
        let (one, two) = ((0xB2, 0x3F, 0xAA), (0xB1, 0x02, 0xAB));
        let outer = (seed >> 24 << 8 | seed & 0xFF) as u16;
        let high = reference(key, one) | reference(outer, two);
        let low = reference((seed >> 8) as u16, one) | reference(high, two);
        u32::from(high) << 16 | u32::from(low)
    }

    #[test]
    fn answer_matches_a_reference_without_signed_division() {
        assert_eq!(answer([0; 4], 0), [0; 4]);
        for x in 0..=u16::MAX {
            let wide = u32::from(x);
            let cases = [
                (0, x),
                (wide << 8, 0),
                (wide >> 8 << 24 | wide & 0xFF, 0),
                (wide.wrapping_mul(0x9E37_79B1), x ^ 0xA5C3),
            ];
            for (seed, key) in cases {
                let got = u32::from_be_bytes(answer(seed.to_be_bytes(), key));
                assert_eq!(got, reference_answer(seed, key), "{seed:08X} {key:04X}");
                assert_eq!(got & 0x8000_8000, 0, "{seed:08X} {key:04X}");
            }
        }
    }
}
