//! The platform side of Bluetooth LE, on btleplug. btleplug is asynchronous;
//! it runs on a runtime of its own, and every call here waits for it with a
//! time limit, so that the rest of argamak stays synchronous.

use super::ble::{Channel, Characteristic, Found, Radio, Service};
use btleplug::api::{
    Central, CharPropFlags, Characteristic as GattCharacteristic, Manager as _, Peripheral as _,
    ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::StreamExt;
use std::future::Future;
use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::Duration;
use tokio::runtime::{Handle, Runtime};

/// How long a scan listens.
const LISTEN: Duration = Duration::from_secs(6);
/// The first call may wait while the system asks for the permission.
const START: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(15);
const SETUP: Duration = Duration::from_secs(10);
/// Switching notifications on is when an adapter may ask to be paired, and a
/// person has to answer.
const SUBSCRIBE: Duration = Duration::from_secs(30);
const WRITE: Duration = Duration::from_secs(3);
const SHORT: Duration = Duration::from_secs(5);
/// Notifications nobody has read yet. More than any reply needs.
const WAITING: usize = 2048;

pub(crate) struct Btle {
    runtime: Handle,
    /// The threads behind it.
    threads: Option<Runtime>,
    central: Adapter,
    seen: Vec<Peripheral>,
    connected: Option<Peripheral>,
    notified: Option<Receiver<Vec<u8>>>,
}

fn describe(error: btleplug::Error) -> String {
    match error {
        btleplug::Error::PermissionDenied => "Bluetooth is not allowed for this program. On macOS \
            allow the terminal, or the app that starts argamak, under System Settings, Privacy & \
            Security, Bluetooth"
            .into(),
        other => format!("Bluetooth: {other}"),
    }
}

/// Runs one Bluetooth call, at most for `limit`.
fn run<T: Send + 'static>(
    runtime: &Handle,
    limit: Duration,
    call: impl Future<Output = btleplug::Result<T>> + Send + 'static,
) -> Result<T, String> {
    let (done, result) = sync_channel(1);
    runtime.spawn(async move {
        let outcome = tokio::time::timeout(limit, call).await;
        if done.send(outcome).is_err() {
            // The caller has stopped waiting and has already said so.
        }
    });
    // A call that blocks its thread would not be stopped by the timeout above.
    match result.recv_timeout(limit.saturating_add(Duration::from_secs(1))) {
        Ok(Ok(outcome)) => outcome.map_err(describe),
        _ => Err("Bluetooth did not answer in time".into()),
    }
}

impl Btle {
    pub fn new() -> Result<Btle, String> {
        let threads = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| format!("Bluetooth: {e}"))?;
        let runtime = threads.handle().clone();
        let adapters = run(&runtime, START, async {
            Manager::new().await?.adapters().await
        })?;
        let central = adapters.into_iter().next();
        let central = central.ok_or("this computer has no Bluetooth adapter")?;
        Ok(Btle {
            runtime,
            threads: Some(threads),
            central,
            seen: Vec::new(),
            connected: None,
            notified: None,
        })
    }

    fn peripheral(&self) -> Result<Peripheral, String> {
        self.connected.clone().ok_or("not connected".into())
    }

    /// Whether the system says that the link is closed. When it does not know, the link counts as open.
    fn is_gone(&self) -> bool {
        self.connected.clone().is_some_and(|peripheral| {
            let asked = run(&self.runtime, SHORT, async move {
                peripheral.is_connected().await
            });
            asked == Ok(false)
        })
    }

    fn characteristic(
        peripheral: &Peripheral,
        service: &str,
        uuid: &str,
    ) -> Result<GattCharacteristic, String> {
        peripheral
            .characteristics()
            .into_iter()
            .find(|c| c.service_uuid.to_string() == service && c.uuid.to_string() == uuid)
            .ok_or("the adapter lost a characteristic".into())
    }
}

impl Drop for Btle {
    fn drop(&mut self) {
        // Otherwise a call that blocks its thread would keep the program from ending.
        if let Some(threads) = self.threads.take() {
            threads.shutdown_background();
        }
    }
}

impl Radio for Btle {
    fn scan(&mut self) -> Result<Vec<Found>, String> {
        let central = self.central.clone();
        run(&self.runtime, SHORT, async move {
            central.start_scan(ScanFilter::default()).await
        })?;
        std::thread::sleep(LISTEN);
        let central = self.central.clone();
        self.seen = run(&self.runtime, SHORT, async move {
            central.stop_scan().await?;
            central.peripherals().await
        })?;
        let mut found = Vec::new();
        for peripheral in &self.seen {
            let asked = peripheral.clone();
            let properties = run(
                &self.runtime,
                SHORT,
                async move { asked.properties().await },
            )?;
            if let Some(name) = properties.and_then(|p| p.local_name) {
                found.push(Found {
                    id: peripheral.id().to_string(),
                    name,
                });
            }
        }
        Ok(found)
    }

    fn connect(&mut self, id: &str) -> Result<Vec<Service>, String> {
        let peripheral = self.seen.iter().find(|p| p.id().to_string() == id);
        let peripheral = peripheral.ok_or("the device is gone")?.clone();
        // Kept at once: a connection that is half made is closed again too.
        self.connected = Some(peripheral.clone());
        let connecting = peripheral.clone();
        let discovered = run(
            &self.runtime,
            CONNECT,
            async move { connecting.connect().await },
        )
        .and_then(|()| {
            let asked = peripheral.clone();
            run(&self.runtime, SETUP, async move {
                asked.discover_services().await
            })
        });
        if let Err(e) = discovered {
            self.disconnect();
            return Err(e);
        }
        Ok(peripheral
            .services()
            .into_iter()
            .map(|service| Service {
                uuid: service.uuid.to_string(),
                characteristics: service
                    .characteristics
                    .into_iter()
                    .map(|c| Characteristic {
                        uuid: c.uuid.to_string(),
                        notify: c
                            .properties
                            .intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE),
                        write: c.properties.contains(CharPropFlags::WRITE),
                        write_without_response: c
                            .properties
                            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE),
                    })
                    .collect(),
            })
            .collect())
    }

    fn subscribe(&mut self, channel: &Channel) -> Result<(), String> {
        let peripheral = self.peripheral()?;
        let notify = Self::characteristic(&peripheral, &channel.service, &channel.notify)?;
        // Listening starts first: what arrives before it is lost.
        let listening = peripheral.clone();
        let mut stream = run(&self.runtime, SETUP, async move {
            listening.notifications().await
        })?;
        let (send, notified) = sync_channel(WAITING);
        let wanted = notify.uuid;
        self.runtime.spawn(async move {
            while let Some(notification) = stream.next().await {
                // Stops when nobody reads; the reader then sees a closed link.
                if notification.uuid == wanted && send.try_send(notification.value).is_err() {
                    break;
                }
            }
        });
        self.notified = Some(notified);
        run(&self.runtime, SUBSCRIBE, async move {
            peripheral.subscribe(&notify).await
        })
    }

    fn write(&mut self, channel: &Channel, bytes: &[u8]) -> io::Result<()> {
        let written = self.peripheral().and_then(|peripheral| {
            let to = Self::characteristic(&peripheral, &channel.service, &channel.write)?;
            let how = match channel.confirmed {
                true => WriteType::WithResponse,
                false => WriteType::WithoutResponse,
            };
            let bytes = bytes.to_vec();
            run(&self.runtime, WRITE, async move {
                peripheral.write(&to, &bytes, how).await
            })
        });
        written.map_err(io::Error::other)
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let closed = || io::Error::other("the Bluetooth connection closed");
        let notified = self.notified.as_ref().ok_or_else(closed)?;
        match notified.recv_timeout(timeout) {
            Ok(bytes) => Ok(Some(bytes)),
            // The stack does not end the notifications when the link breaks, and that must not look like a
            // silent car. Not asked when nothing was waited for.
            Err(RecvTimeoutError::Timeout) if !timeout.is_zero() && self.is_gone() => Err(closed()),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(closed()),
        }
    }

    fn disconnect(&mut self) {
        if let Some(peripheral) = self.connected.take() {
            let closed = run(&self.runtime, WRITE, async move {
                peripheral.disconnect().await
            });
            if closed.is_err() {
                // Nothing can be done about a link that will not close. The system closes it when the
                // program ends, and whatever was read before is whole.
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_has_time_to_accept_pairing() {
        assert!(SUBSCRIBE >= Duration::from_secs(30));
    }
}
