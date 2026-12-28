//! One open link for several conversations, one after the other. Opening a Bluetooth adapter again and
//! again is slow, and some are not seen for a while after they were let go.

use super::{Line, Transport};
use crate::common::Source;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

type Link = Box<dyn Transport>;

/// Keeps the link between two conversations.
#[derive(Default)]
pub struct Reused(Arc<Mutex<Option<Link>>>);

impl Reused {
    /// The link of the conversation before, when that ended well. Otherwise a new one from `open`: nothing
    /// more is sent on a connection that nobody can trust.
    pub fn next(&self, open: impl FnOnce() -> Result<Link, String>) -> Result<Link, String> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        let link = match kept {
            Some(link) => link,
            None => open()?,
        };
        Ok(Box::new(Lent {
            source: link.source(),
            link: Some(link),
            home: Arc::clone(&self.0),
        }))
    }
}

/// A link that goes back when the conversation is over.
struct Lent {
    /// `None` once it cannot be trusted any more. It was closed then.
    link: Option<Link>,
    source: Source,
    home: Arc<Mutex<Option<Link>>>,
}

impl Lent {
    fn link(&mut self) -> io::Result<&mut Link> {
        let gone = || io::Error::other("the connection was given up");
        self.link.as_mut().ok_or_else(gone)
    }
}

impl Transport for Lent {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.link()?.send(line)
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.link()?.receive(timeout)
    }

    fn source(&self) -> Source {
        self.source
    }

    fn remark(&mut self, what: &str) {
        if let Some(link) = &mut self.link {
            link.remark(what);
        }
    }

    fn give_up(&mut self, cause: &str) {
        if let Some(mut link) = self.link.take() {
            link.give_up(cause);
        }
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        // After a mistake in the program the state is not known either.
        if !std::thread::panicking() {
            let mut home = self.home.lock().unwrap_or_else(PoisonError::into_inner);
            *home = self.link.take();
        }
    }
}
