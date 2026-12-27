//! What the tests of the core share: a configuration, a simulated car that can be told to
//! misbehave, and directories of their own.

#![allow(dead_code)] // each test program uses a part of it

use argamak::car::Config;
use argamak::common::Source;
use argamak::knowledge;
use argamak::link::sim::Simulator;
use argamak::link::{Line, Target, Transport};
use argamak::read;
use std::io;
use std::path::{Path, PathBuf};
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
    }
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
