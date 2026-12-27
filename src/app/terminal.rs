//! A person at a terminal. Changes need one: a phrase has to be typed there. Everything is said on
//! the error stream, so that a result on stdout stays clean.
//!
//! This is a barrier, not a proof. A program with a shell could pretend to be a person, which is one
//! reason why only the simulator can be changed at all.

use crate::common::clean;
use std::io::{IsTerminal, stderr, stdin};

pub struct Person(());

impl Person {
    pub fn at_terminal() -> Result<Person, String> {
        match stdin().is_terminal() && stderr().is_terminal() {
            true => Ok(Person(())),
            false => Err(
                "this command needs a person at a terminal, who has to type a phrase. A program or \
                 an assistant can create and show plans, and nothing more"
                    .into(),
            ),
        }
    }

    pub fn tell(&self, text: &str) {
        eprintln!("{}", text.trim_end());
    }

    /// Asks for a phrase. `None` when the person typed nothing. Whether it is the right one is
    /// judged where the change is made.
    pub fn ask(&self, phrase: &str) -> Option<String> {
        // A plan comes from a file that anybody may have edited.
        eprintln!(
            "\nTo go on, type:  {}\nTo stop, press Enter.",
            clean(phrase)
        );
        eprint!("> ");
        let mut typed = String::new();
        stdin().read_line(&mut typed).ok()?;
        let typed = typed.trim().to_owned();
        (!typed.is_empty()).then_some(typed)
    }
}
