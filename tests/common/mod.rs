//! What the tests of the core share: a configuration, a simulated car that can be told to
//! misbehave, and directories of their own.

#![allow(dead_code)] // each test program uses a part of it

pub mod ivi;
pub mod late;

use argamak::car::Config;
use argamak::common::Source;
use argamak::knowledge;
use argamak::link::sim::Simulator;
use argamak::link::{Line, Target, Transport};
use argamak::read;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Log = Arc<Mutex<Vec<String>>>;

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zones")
}

pub fn simulated() -> Target {
    Target::Simulator { memory: None }
}

pub fn config(profile: &str, definitions: Option<&str>) -> Config {
    Config {
        target: simulated(),
        profile: knowledge::load(profile).unwrap(),
        zones_dir: Some(fixtures()),
        definitions: definitions.map(str::to_owned),
        special_session: Default::default(),
    }
}

/// The same, with the extended session allowed for one module.
pub fn with_session(mut config: Config, module: &str) -> Config {
    // Not checked here, so that a test can name a safety module too.
    config.special_session.insert(module.to_owned());
    config
}

pub fn psa() -> Config {
    config("psa-aee2010", None)
}

/// A simulated car that gives these answers, command by command.
pub fn car(misbehave: &[(&str, &str)]) -> Box<Simulator> {
    let mut car = Simulator::new();
    for (command, reply) in misbehave {
        car.answer(command, reply);
    }
    Box::new(car)
}

/// The same with the list of everything that is written to it.
pub fn logged(misbehave: &[(&str, &str)]) -> (Box<Simulator>, Log) {
    let car = car(misbehave);
    let log = car.log();
    (car, log)
}

/// The simulator posing as a serial port, to see what a real car's results say.
pub struct Vehicle(pub Box<Simulator>);

impl Transport for Vehicle {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.0.send(line)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.0.receive(timeout)
    }
    fn source(&self) -> Source {
        Source::Vehicle
    }
}

pub fn vehicle(misbehave: &[(&str, &str)]) -> Box<Vehicle> {
    Box::new(Vehicle(car(misbehave)))
}

/// Reads the zones of a module, or one of them.
pub fn read_zones(
    config: &Config,
    car: Box<dyn Transport>,
    module: &str,
    zone: Option<&str>,
) -> Result<read::Zones, String> {
    let plan = read::plan_zones(config, module, zone)?;
    read::read_zones(config, car, plan, false)
}

/// What was written after the first time `command` was.
pub fn sent_after(log: &Mutex<Vec<String>>, command: &str) -> Vec<String> {
    let log = log.lock().unwrap();
    let at = log.iter().position(|c| c == command).unwrap();
    log[at + 1..].to_vec()
}

pub fn times(log: &Mutex<Vec<String>>, command: &str) -> usize {
    log.lock().unwrap().iter().filter(|c| *c == command).count()
}

/// An empty directory of its own.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("argamak-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every way to write bytes that this could be found by.
pub fn traces(secret: &[u8]) -> Vec<String> {
    let pairs: Vec<String> = secret.iter().map(|b| format!("{b:02X}")).collect();
    // Three bytes in a row are in one frame somewhere, whatever the first one is.
    let mut found: Vec<String> = pairs.windows(3).map(|three| three.join(" ")).collect();
    found.push(pairs.concat());
    found.push(String::from_utf8_lossy(secret).into_owned());
    found
}

pub fn assert_hidden(text: &str, secret: &[u8]) {
    for trace in traces(secret) {
        assert!(!text.contains(&trace), "{trace} is in\n{text}");
    }
}

/// A directory of its own in which the program is started.
pub struct Desk(pub PathBuf);

impl Desk {
    pub fn new(name: &str) -> Desk {
        Desk(scratch(name))
    }

    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_argamak"))
            .env("ARGAMAK_STORE", self.0.join("store"))
            .env("ARGAMAK_ZONES_DIR", fixtures())
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Numbers that look random and are the same in every run, so that a failure can be repeated.
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, end: usize) -> usize {
        (self.next() >> 8) as usize % end.max(1)
    }

    /// True about `percent` times in a hundred.
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }

    pub fn bytes(&mut self, most: usize) -> Vec<u8> {
        let length = self.below(most + 1);
        (0..length).map(|_| self.next() as u8).collect()
    }

    /// The same bytes with something lost, doubled, changed or put in.
    pub fn damaged(&mut self, whole: &[u8]) -> Vec<u8> {
        let mut bytes = whole.to_vec();
        for _ in 0..=self.below(3) {
            let at = self.below(bytes.len());
            let end = (at + self.below(12)).min(bytes.len());
            match self.below(6) {
                0 => drop(bytes.drain(at..end)),
                1 => bytes.truncate(at),
                2 => {
                    let again = bytes[at..end].to_vec();
                    bytes.splice(at..at, again);
                }
                3 => {
                    let noise = self.bytes(8);
                    bytes.splice(at..end, noise);
                }
                4 => {
                    // still the right kind of character, which gets further
                    let digit = b"0123456789ABCDEF"[self.below(16)];
                    if let Some(byte) = bytes[at..].iter_mut().find(|b| b.is_ascii_hexdigit()) {
                        *byte = digit;
                    }
                }
                _ => {
                    let number =
                        self.pick(&["-1", "0", "99999999999999999999", "null", "[]", "\"\""]);
                    bytes.splice(at..end, number.bytes());
                }
            }
        }
        bytes
    }
}
