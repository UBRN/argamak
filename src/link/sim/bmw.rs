//! Made-up control units of the BMW and MINI kind. They all hear one identifier, 6F1: the first data
//! byte of a frame says which unit is meant, and a unit answers on 600 plus its address with the
//! tester's byte F1 in front. Every value here is invented.

use super::adapter::Adapter;
use super::car::SILENCE;
use super::psa;

/// Engine, gearbox, gateway, body, instruments, head unit, climate, roof, and three safety units.
const UNITS: [u8; 11] = [
    0x01, 0x10, 0x12, 0x18, 0x29, 0x30, 0x40, 0x56, 0x60, 0x63, 0x78,
];
/// Airbag, brakes and steering give their fault codes only.
const SAFETY: [u8; 3] = [0x01, 0x29, 0x30];
const ENGINE: u8 = 0x12;
const BRAKES: u8 = 0x29;
/// This one says "response pending" before its long identification.
const BODY: u8 = 0x40;

/// What the adapter prints for a request to the unit at `address`.
pub(super) fn ask(adapter: &Adapter, address: u8, request: &[u8]) -> String {
    let answers_as = format!("6{address:02X}");
    let heard = UNITS.contains(&address) && adapter.request_id() == "6F1";
    if !heard || adapter.filter != answers_as {
        return SILENCE.into();
    }
    let reply = adapter.addressed_frames(&answers_as, &answer(address, request));
    if address != BODY || request != [0x22, 0xF1, 0x01] {
        return reply;
    }
    let wait = adapter.addressed_frames(&answers_as, &psa::refusal(request, 0x78));
    format!("{wait}\r{reply}")
}

fn answer(address: u8, request: &[u8]) -> Vec<u8> {
    match request {
        [0x19, 0x02, _] => psa::codes(match address {
            // P0171 stored, and C1234-56 active and stored
            ENGINE => &[[0x01, 0x71, 0x00, 0x08]],
            BRAKES => &[[0x52, 0x34, 0x56, 0x09]],
            _ => &[],
        }),
        [0x22, ..] if SAFETY.contains(&address) => psa::other(request),
        // Software and hardware numbers, over several frames.
        [0x22, 0xF1, 0x01] => {
            let one = [0x00, address, 0x00, 0x01, 0x02, 0x03];
            psa::zone(request, &[one; 4].concat())
        }
        [0x22, 0xF1, 0x50] => psa::zone(request, &[0x00, address, 0x01]),
        [0x22, 0xF1, 0x8C] => psa::zone(request, format!("SIMBMW{address:02X}SERIAL").as_bytes()),
        [0x22, 0xF1, 0x90] => psa::zone(request, b"TEST0000000000001"),
        _ => psa::other(request),
    }
}
