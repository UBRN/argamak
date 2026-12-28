//! The way to an adapter: a serial port, Bluetooth LE, a web page, or the simulator. A link carries lines of
//! text one way and bytes the other. What they mean is the business of the car layer.
//!
//! What may be sent is decided by types. Every link takes a [`Line`]. A [`ChangeLine`], which
//! changes something in a car, is taken only by a [`ChangeTransport`], and only the simulator is
//! one. No setting can send a change to a real adapter: there is no function that would take it.

pub mod ble;
mod line;
#[cfg(not(target_family = "wasm"))]
mod radio;
mod reused;
#[cfg(not(target_family = "wasm"))]
pub mod serial;
pub mod sim;
mod target;
#[cfg(target_family = "wasm")]
pub mod web;

pub use line::{ChangeLine, Line};
pub use reused::Reused;
pub use target::Target;

use crate::common::Source;
use std::io;
use std::time::Duration;

pub trait Transport: Send {
    fn send(&mut self, line: &Line) -> io::Result<()>;
    /// Waits up to `timeout` for more bytes. `None` means nothing arrived.
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
    fn source(&self) -> Source;
    /// Told at the end of a conversation after which nobody knows what state the adapter is in.
    fn give_up(&mut self, _cause: &str) {}
    /// Told what a reply meant that a person who looks at the conversation later has to know.
    fn remark(&mut self, _what: &str) {}
}

/// A link that also takes changes. Only the simulator is one. The compiler keeps every other layer
/// from making another, and tests/layers.rs finds one that is made in this layer:
///
/// ```compile_fail
/// use argamak::link::{ChangeLine, ChangeTransport, serial::Serial};
/// impl ChangeTransport for Serial {
///     fn send_change(&mut self, _: &ChangeLine) -> std::io::Result<()> {
///         Ok(())
///     }
/// }
/// ```
pub trait ChangeTransport: Transport + sealed::Sealed {
    fn send_change(&mut self, line: &ChangeLine) -> io::Result<()>;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::link::sim::Simulator {}
}

/// Stops the build when a type is a [`ChangeTransport`]: the name `known` then has two meanings. This
/// is a second look at the links to real cars; a new one belongs in the list below.
macro_rules! cannot_change_a_car {
    ($($link:ty),+) => {$(
        const _: fn() = || {
            trait Ambiguous<Marker> {
                fn known() {}
            }
            impl<T: ?Sized> Ambiguous<()> for T {}
            impl<T: ?Sized + ChangeTransport> Ambiguous<u8> for T {}
            let _ = <$link as Ambiguous<_>>::known;
        };
    )+};
}

// Opening this path is a decision about the design, not about this list.
cannot_change_a_car!(ble::Ble);
#[cfg(not(target_family = "wasm"))]
cannot_change_a_car!(serial::Serial);
#[cfg(target_family = "wasm")]
cannot_change_a_car!(web::Web);
