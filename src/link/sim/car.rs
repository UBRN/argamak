//! The simulated control units, and which address reaches which of them.

use super::adapter::Adapter;
use super::bmw;
use super::memory::Memory;
use super::psa::{self, PsaUnit, Reply};
use std::io;
use std::path::PathBuf;

/// C1234-56 active and stored, U0100-00 stored.
const ABS_CODES: [[u8; 4]; 2] = [[0x52, 0x34, 0x56, 0x09], [0xC1, 0x00, 0x00, 0x08]];
/// C0545-49 stored.
const STEERING_CODES: [[u8; 4]; 1] = [[0x45, 0x45, 0x49, 0x08]];

pub(super) const SILENCE: &str = "NO DATA";

pub(super) struct Car {
    pub engine_off: bool,
    reads: u32,
    body: PsaUnit,
    multimedia: PsaUnit,
    memory: Memory,
}

impl Default for Car {
    fn default() -> Car {
        Car {
            engine_off: false,
            reads: 0,
            body: psa::body_computer(),
            multimedia: psa::multimedia(),
            memory: Memory::default(),
        }
    }
}

impl Car {
    pub fn with_memory(file: Option<PathBuf>) -> Result<Car, String> {
        let mut car = Car {
            memory: Memory::load(file)?,
            ..Car::default()
        };
        for unit in [&mut car.body, &mut car.multimedia] {
            for (zone, bytes) in car.memory.of(unit.name) {
                unit.remember(zone, bytes);
            }
        }
        Ok(car)
    }

    /// One request, as hex digits. Gives what the adapter prints for the answer.
    pub fn ask(&mut self, adapter: &Adapter, command: &str) -> io::Result<String> {
        let Some(request) = request(command) else {
            return Ok("?".into());
        };
        let id = adapter.request_id();
        // A module is reached only with the matching identifier length.
        if (id.len() == 8) != adapter.long_ids {
            return Ok(SILENCE.into());
        }
        // With an address byte in front only the unit at that address knows what is asked.
        if let Some(address) = adapter.address {
            return Ok(bmw::ask(adapter, address, &request));
        }
        let (answers_as, unit) = match (id.as_str(), adapter.filter.as_str()) {
            ("" | "7DF", _) => {
                return Ok(match self.engine(&request) {
                    Some(reply) => adapter.frames("7E8", &reply),
                    None => SILENCE.into(),
                });
            }
            ("752", "652") => ("652", &mut self.body),
            ("764", "664") => ("664", &mut self.multimedia),
            _ => return Ok(simple_module(adapter, &id, &request)),
        };
        let reply = unit.answer(&request);
        if let Some((zone, bytes)) = unit.take_written() {
            // A change that is not on disk would be gone at the next start, so the answer is held back.
            self.memory.keep(unit.name, zone, &bytes)?;
        }
        Ok(match reply {
            Reply::Now(reply) => adapter.frames(answers_as, &reply),
            Reply::Later(reply) => {
                let wait = psa::refusal(&request, 0x78);
                let [wait, reply] = [&wait, &reply].map(|m| adapter.frames(answers_as, m));
                format!("{wait}\r{reply}")
            }
            Reply::Never => SILENCE.into(),
        })
    }

    fn engine(&mut self, request: &[u8]) -> Option<Vec<u8>> {
        self.reads = self.reads.wrapping_add(1);
        // A value that moves a little, so that minimum and maximum differ.
        let step = (self.reads % 7) as u8;
        let about = |value: u8| value.saturating_add(step);
        let data: Vec<u8> = match request {
            [0x01, pid] => match pid {
                // 01 04 05 06 07 0B 0C 0D 0E 0F 11, then more in the next range
                0x00 => vec![0x9E, 0x3E, 0x80, 0x01],
                0x20 => vec![0x00, 0x00, 0x00, 0x01],
                0x40 => vec![0x40, 0x00, 0x00, 0x00],
                // the light is on for one code; of the self-tests that of the fuel vapour is open
                0x01 => vec![0x81, 0x07, 0x65, 0x04],
                0x04 => vec![about(0x40)],
                0x05 => vec![0x7B],
                0x06 => vec![about(0x8A)],
                0x07 => vec![0x93],
                0x0B => vec![about(0x23)],
                0x0C if self.engine_off => vec![0x00, 0x00],
                0x0C => vec![0x0C, 0x80 | step << 3],
                0x0D => vec![0x00],
                0x0E => vec![about(0x90)],
                0x0F => vec![0x44],
                0x11 => vec![0x22],
                0x42 => vec![0x37, about(0x78)],
                _ => return None,
            },
            // What was kept when P0171 was stored: 02 04 05 0C 0D.
            [0x02, pid, 0x00] => match pid {
                0x00 => vec![0x58, 0x18, 0x00, 0x00],
                0x02 => vec![0x01, 0x71],
                0x04 => vec![0x66],
                0x05 => vec![0x7B],
                0x0C => vec![0x1A, 0xF8],
                0x0D => vec![0x32],
                _ => return None,
            },
            // The first oxygen sensor and the catalyst; the catalyst does not pass.
            [0x06, monitor] => match monitor {
                0x00 => vec![0x80, 0x00, 0x00, 0x01],
                0x20 => vec![0x80, 0x00, 0x00, 0x00],
                0x01 => vec![0x81, 0x0A, 0x0B, 0xB0, 0x00, 0x00, 0x0F, 0xA0],
                0x21 => vec![0x80, 0x24, 0x01, 0x2C, 0x00, 0x00, 0x00, 0xC8],
                _ => return None,
            },
            [0x09, kind] => match kind {
                0x00 => vec![0x54, 0x40, 0x00, 0x00],
                0x02 => [&[1][..], b"TEST0000000000001"].concat(),
                0x04 => [&[1][..], b"SIMCALIBRATION01"].concat(),
                0x06 => vec![0x01, 0x51, 0x4D, 0x00, 0x01],
                0x0A => [&[1][..], b"ECM\0-EngineControl\0\0"].concat(),
                _ => return None,
            },
            [0x03] => vec![0x01, 0x01, 0x71],
            [0x07] | [0x0A] => vec![0x00],
            _ => return None,
        };
        let (service, rest) = request.split_first()?;
        Some([&[service.wrapping_add(0x40)], rest, &data].concat())
    }
}

fn request(command: &str) -> Option<Vec<u8>> {
    let pairs = command.as_bytes().chunks(2).map(|pair| match pair {
        [_, _] => std::str::from_utf8(pair).ok(),
        _ => None,
    });
    let bytes: Option<Vec<u8>> = pairs
        .map(|pair| u8::from_str_radix(pair?, 16).ok())
        .collect();
    bytes.filter(|bytes| !bytes.is_empty())
}

/// The modules that remember nothing.
fn simple_module(adapter: &Adapter, id: &str, request: &[u8]) -> String {
    let safety = |codes: &[[u8; 4]]| match request {
        [0x19, 0x02, _] => psa::codes(codes),
        _ => psa::other(request),
    };
    let (answers_as, reply) = match (id, adapter.filter.as_str()) {
        ("6AD", "68D") => ("68D", safety(&ABS_CODES)),
        ("744", "644") => ("644", safety(&[])),
        ("6B5", "695") => ("695", safety(&STEERING_CODES)),
        ("1DD01A01", "1F402E80") => ("1F402E80", long_module(request)),
        ("1DD01630", "1EC60E80") => ("1EC60E80", long_module(request)),
        ("1DD01632", "1EC64E80") => ("1EC64E80", long_module(request)),
        _ => return SILENCE.into(),
    };
    adapter.frames(answers_as, &reply)
}

/// A module on a 29-bit identifier: part numbers and a serial number, all invented.
fn long_module(request: &[u8]) -> Vec<u8> {
    let part = [0x99, 0x99, 0x99, 0x99, b' ', b'A', b'A'];
    match request {
        [0x22, 0xF1, 0x20 | 0x2A] => psa::zone(request, &part),
        [0x22, 0xF1, 0x2E] => psa::zone(request, &[&[1][..], &part].concat()),
        [0x22, 0xF1, 0x8C] => psa::zone(request, b"SIM1"),
        _ => psa::other(request),
    }
}
