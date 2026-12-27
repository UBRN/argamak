//! A person at a terminal. Changes need one: a phrase has to be typed there. Everything is said on
//! the error stream, so that a result on stdout stays clean.
//!
//! This is a barrier, not a proof. A program with a shell could pretend to be a person, which is one
//! reason why only the simulator can be changed at all.

use crate::common::clean;
use std::io::{IsTerminal, Write, stderr, stdin};

/// Says something beside the result, on the error stream.
pub fn aside(text: &str) {
    if stderr().write_all(text.as_bytes()).is_err() {
        // Nobody listens there any more, and there is no other place to say it. The exit status still
        // tells how it ended.
    }
}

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
        aside(&format!("{}\n", text.trim_end()));
    }

    /// Asks for a phrase. `None` when the person typed nothing. Whether it is the right one is
    /// judged where the change is made.
    pub fn ask(&self, phrase: &str) -> Option<String> {
        // A plan comes from a file that anybody may have edited.
        aside(&format!(
            "\nTo go on, type:  {}\nTo stop, press Enter.\n> ",
            clean(phrase)
        ));
        let mut typed = String::new();
        if let Err(error) = stdin().read_line(&mut typed) {
            self.tell(&format!("what was typed could not be read: {error}"));
            return None;
        }
        let typed = typed.trim().to_owned();
        (!typed.is_empty()).then_some(typed)
    }
}
