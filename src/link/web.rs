//! The adapter as a web page has it. The page holds the connection, over Web Bluetooth or through the
//! app around it; here are only the bytes. `web/core.js` is the other side.

use super::ble::check_name;
use super::{Line, Transport};
use crate::common::Source;
use std::io;
use std::time::Duration;

#[link(wasm_import_module = "argamak")]
unsafe extern "C" {
    /// Sends `length` bytes. Anything but 0 means that they may not have gone out whole.
    safe fn send(bytes: *const u8, length: usize) -> i32;
    /// Waits so many milliseconds for bytes from the adapter. Gives how many there are, 0 when the
    /// time is over, and a negative number when the connection is closed.
    safe fn wait(milliseconds: f64) -> i32;
    /// Puts the bytes that `wait` spoke of into this place, which holds exactly that many.
    safe fn take(into: *mut u8);
    /// Nobody knows what state the adapter is in. The page makes a new connection before the next question.
    safe fn give_up();
}

pub struct Web(());

impl Web {
    pub fn open(name: &str) -> Result<Web, String> {
        check_name(name)?;
        Ok(Web(()))
    }
}

impl Transport for Web {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        let bytes = line.wire();
        match send(bytes.as_ptr(), bytes.len()) {
            0 => Ok(()),
            _ => Err(io::Error::other("the Bluetooth connection did not take it")),
        }
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let length = usize::try_from(wait(timeout.as_secs_f64() * 1000.0))
            .map_err(|_| io::Error::other("the Bluetooth connection closed"))?;
        if length == 0 {
            return Ok(None);
        }
        let mut bytes = vec![0; length];
        take(bytes.as_mut_ptr());
        Ok(Some(bytes))
    }

    fn source(&self) -> Source {
        Source::Vehicle
    }

    fn give_up(&mut self, _cause: &str) {
        give_up();
    }
}
