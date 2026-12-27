//! Time as it passes, and waiting. In a web page both come from the browser: there the standard library
//! has no clock, and a wait has to let the page go on. `web/core.js` is the other side.

#[cfg(not(target_family = "wasm"))]
pub use std::{thread::sleep, time::Instant};

#[cfg(target_family = "wasm")]
pub use page::{Instant, now, sleep};

#[cfg(target_family = "wasm")]
mod page {
    use std::time::Duration;

    #[link(wasm_import_module = "argamak")]
    unsafe extern "C" {
        /// Milliseconds since 1970, which never go back while the page is open.
        safe fn clock() -> f64;
        /// Comes back after so many milliseconds. The browser does its other work in between.
        safe fn pause(milliseconds: f64);
    }

    #[derive(Clone, Copy, Debug)]
    pub struct Instant(f64);

    impl Instant {
        pub fn now() -> Instant {
            Instant(clock())
        }

        pub fn elapsed(&self) -> Duration {
            Duration::try_from_secs_f64((clock() - self.0) / 1000.0).unwrap_or_default()
        }
    }

    /// Since 1970.
    pub fn now() -> Duration {
        Instant(0.0).elapsed()
    }

    pub fn sleep(time: Duration) {
        pause(time.as_secs_f64() * 1000.0);
    }
}
