//! The program's own reading code over an adapter that says the recorded lines.

use super::data::Asked;
use argamak::car::{Answers, AtCommand, Config, Elm, ElmError, Request, start};
use argamak::common::Source;
use argamak::knowledge::{self, CanId};
use argamak::link::{Line, Target, Transport};
use argamak::read;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Says yes to every setting, and these lines to every request.
#[derive(Clone, Default)]
struct Replay {
    reply: Arc<Mutex<String>>,
    waiting: Option<Vec<u8>>,
}

impl Replay {
    fn say(&self, lines: &[String]) {
        let reply: String = lines.iter().map(|line| format!("{line}\r")).collect();
        *self.reply.lock().unwrap() = format!("{reply}\r>");
    }
}

impl Transport for Replay {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        assert_ne!(line.text(), "1003", "nobody allowed another session");
        let text = match line.text() {
            "ATZ" => "ELM327 v1.5\r\r>".to_owned(),
            text if text.starts_with("AT") => "OK\r\r>".to_owned(),
            _ => self.reply.lock().unwrap().clone(),
        };
        self.waiting = Some(text.into_bytes());
        Ok(())
    }

    fn receive(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
        Ok(self.waiting.take())
    }

    fn source(&self) -> Source {
        Source::Simulator
    }
}

/// One conversation, with the car or with one unit.
pub struct Talk {
    elm: Elm<Replay>,
    adapter: Replay,
    asked: Asked,
}

impl Talk {
    pub fn new(asked: Asked) -> Talk {
        let adapter = Replay::default();
        let (mut elm, _) = start(Box::new(adapter.clone())).unwrap();
        if let Asked::Address(address) = asked {
            elm.configure(AtCommand::ExtendedAddress(address)).unwrap();
        }
        Talk {
            elm,
            adapter,
            asked,
        }
    }

    /// Asks as the program asks a unit that is not for safety, and with the usual reasons to ask again.
    pub fn ask(&mut self, request: &Request, lines: &[String]) -> Result<Answers, ElmError> {
        self.adapter.say(lines);
        match self.asked.only() {
            None => self.elm.request(request),
            Some(id) => {
                let answer = self.elm.request_from(id, request);
                Ok([(id, answer)].into())
            }
        }
    }

    /// Whether nothing more is sent on it.
    pub fn is_over(&self) -> bool {
        self.elm.lost().is_some()
    }
}

/// What `dtc --module` says when this is the answer to every request: whether the list counts, and how many
/// codes it has. `None` for a question to the whole car, and when there is no list at all.
pub fn list(asked: Asked, lines: &[String]) -> Option<(bool, usize)> {
    let mut config = Config {
        target: Target::Simulator { memory: None },
        profile: knowledge::load("bmw-fg").unwrap(),
        zones_dir: None,
        definitions: None,
        special_session: Default::default(),
    };
    let module = config.profile.modules.first_mut().unwrap();
    (module.rx, module.safety) = (asked.only()?, false);
    (module.tx, module.address) = match asked {
        Asked::Address(address) => (CanId::standard(0x6F1), Some(address)),
        // Nothing depends on it here.
        _ => (CanId::standard(0x700), None),
    };
    let name = module.name.clone();
    let adapter = Replay::default();
    adapter.say(lines);
    let found = read::module_faults(&config, Box::new(adapter), &name).ok()?;
    Some((found.ok, found.codes.map_or(0, |codes| codes.len())))
}
