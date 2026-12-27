//! The only place where a request for the car can be made. It is an allowlist.

/// The status bits asked for with service 19 02: test failed now (01) and
/// confirmed, that is stored (08).
pub const FAULT_MASK: u8 = 0x09;

/// The number of the only freeze frame that the standard asks every car for.
const FRAME: u8 = 0x00;

/// A request that passed the guard. What it can be is written down in [`Allowed`] and nowhere else,
/// so there is no way to make another one.
///
/// The one for the extended session nobody can make outside of this layer. [`Session`](super::Session)
/// sends it when a person allowed that for this unit:
///
/// ```compile_fail
/// argamak::car::Request::extended_session();
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request(Allowed);

/// The allowlist. It holds only what an operation uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Allowed {
    StoredCodes,
    PendingCodes,
    PermanentCodes,
    /// Current data, one parameter at a time.
    CurrentData(u8),
    /// One value the car kept from the moment a fault was stored.
    FreezeFrame(u8),
    /// The results of the tests a car makes of its own parts, one monitor at a time.
    TestResults(u8),
    /// The vehicle number, the calibrations and the like, one kind at a time.
    VehicleInfo(u8),
    /// One data identifier.
    Identifier(u16),
    /// Fault codes of one module that are active now or stored.
    ModuleCodes,
    DefaultSession,
    ExtendedSession,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("refused by the read-only guard")]
pub struct Refused;

impl Request {
    /// Takes bytes only when they are one of the allowed requests. The one for the extended session is
    /// refused, because bytes do not say whether a person allowed it.
    pub fn new(bytes: &[u8]) -> Result<Request, Refused> {
        Ok(Request(match *bytes {
            [0x03] => Allowed::StoredCodes,
            [0x07] => Allowed::PendingCodes,
            [0x0A] => Allowed::PermanentCodes,
            [0x01, pid] => Allowed::CurrentData(pid),
            [0x02, pid, FRAME] => Allowed::FreezeFrame(pid),
            [0x06, monitor] => Allowed::TestResults(monitor),
            [0x09, kind] => Allowed::VehicleInfo(kind),
            [0x22, high, low] => Allowed::Identifier(u16::from_be_bytes([high, low])),
            [0x19, 0x02, FAULT_MASK] => Allowed::ModuleCodes,
            [0x10, 0x01] => Allowed::DefaultSession,
            _ => return Err(Refused),
        }))
    }

    pub fn current_data(pid: u8) -> Request {
        Request(Allowed::CurrentData(pid))
    }

    pub fn freeze_frame(pid: u8) -> Request {
        Request(Allowed::FreezeFrame(pid))
    }

    pub fn test_results(monitor: u8) -> Request {
        Request(Allowed::TestResults(monitor))
    }

    pub fn vehicle_info(kind: u8) -> Request {
        Request(Allowed::VehicleInfo(kind))
    }

    pub fn stored_codes() -> Request {
        Request(Allowed::StoredCodes)
    }

    pub fn pending_codes() -> Request {
        Request(Allowed::PendingCodes)
    }

    pub fn permanent_codes() -> Request {
        Request(Allowed::PermanentCodes)
    }

    pub fn read_identifier(did: u16) -> Request {
        Request(Allowed::Identifier(did))
    }

    pub fn module_codes() -> Request {
        Request(Allowed::ModuleCodes)
    }

    pub fn default_session() -> Request {
        Request(Allowed::DefaultSession)
    }

    pub(super) fn extended_session() -> Request {
        Request(Allowed::ExtendedSession)
    }

    pub fn service(&self) -> u8 {
        match self.0 {
            Allowed::StoredCodes => 0x03,
            Allowed::PendingCodes => 0x07,
            Allowed::PermanentCodes => 0x0A,
            Allowed::CurrentData(_) => 0x01,
            Allowed::FreezeFrame(_) => 0x02,
            Allowed::TestResults(_) => 0x06,
            Allowed::VehicleInfo(_) => 0x09,
            Allowed::Identifier(_) => 0x22,
            Allowed::ModuleCodes => 0x19,
            Allowed::DefaultSession | Allowed::ExtendedSession => 0x10,
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![self.service()];
        match self.0 {
            Allowed::StoredCodes | Allowed::PendingCodes | Allowed::PermanentCodes => {}
            Allowed::CurrentData(id) | Allowed::TestResults(id) | Allowed::VehicleInfo(id) => {
                bytes.push(id);
            }
            Allowed::FreezeFrame(pid) => bytes.extend([pid, FRAME]),
            Allowed::Identifier(did) => bytes.extend(did.to_be_bytes()),
            Allowed::ModuleCodes => bytes.extend([0x02, FAULT_MASK]),
            Allowed::DefaultSession => bytes.push(0x01),
            Allowed::ExtendedSession => bytes.push(0x03),
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn only_allowlisted_services_pass() {
        let mut passed = BTreeSet::new();
        for service in 0..=255u8 {
            for len in 1..=8 {
                let mut bytes = vec![0u8; len];
                bytes[0] = service;
                // Services with a restricted second byte get a permitted one here.
                if service == 0x10 && len > 1 {
                    bytes[1] = 0x01;
                }
                if service == 0x19 && len == 3 {
                    bytes.copy_from_slice(&[0x19, 0x02, FAULT_MASK]);
                }
                // A freeze frame is asked for with its number, and only number 0 passes: it is 0 here.
                if Request::new(&bytes).is_ok() {
                    passed.insert(service);
                }
            }
        }
        let allowed = [0x01, 0x02, 0x03, 0x06, 0x07, 0x09, 0x0A, 0x10, 0x19, 0x22];
        assert_eq!(passed, BTreeSet::from(allowed));
    }

    /// What is sent is what was let in, and what the program makes itself is let in too.
    #[test]
    fn a_request_is_sent_as_the_bytes_that_passed() {
        for request in [
            Request::stored_codes(),
            Request::pending_codes(),
            Request::permanent_codes(),
            Request::current_data(0x0C),
            Request::freeze_frame(0x0C),
            Request::test_results(0x21),
            Request::vehicle_info(0x02),
            Request::read_identifier(0xF190),
            Request::module_codes(),
            Request::default_session(),
        ] {
            let bytes = request.bytes();
            assert_eq!(bytes[0], request.service());
            assert_eq!(Request::new(&bytes), Ok(request), "{bytes:02X?}");
        }
        assert_eq!(Request::extended_session().bytes(), [0x10, 0x03]);
    }

    #[test]
    fn only_the_default_session_passes_and_no_tester_present() {
        for sub in 0..=255u8 {
            let session = Request::new(&[0x10, sub]).is_ok();
            assert_eq!(session, sub == 0x01, "10 {sub:02X}");
            assert!(Request::new(&[0x3E, sub]).is_err(), "3E {sub:02X}");
        }
    }

    #[test]
    fn service_19_passes_in_one_shape_only() {
        for sub in 0..=255u8 {
            for mask in 0..=255u8 {
                let passed = Request::new(&[0x19, sub, mask]).is_ok();
                assert_eq!(
                    passed,
                    sub == 0x02 && mask == 0x09,
                    "19 {sub:02X} {mask:02X}"
                );
            }
        }
        assert!(Request::new(&[0x19, 0x02]).is_err());
        assert!(Request::new(&[0x19, 0x02, 0x09, 0x00]).is_err());
        // clearing codes is another service and stays out
        assert!(Request::new(&[0x14, 0xFF, 0xFF, 0xFF]).is_err());
    }

    /// Clearing codes, controlling a part of the car, starting a routine, unlocking and writing.
    #[test]
    fn nothing_that_makes_a_car_do_something_passes() {
        for service in [
            0x04, 0x08, 0x11, 0x14, 0x27, 0x28, 0x2E, 0x2F, 0x31, 0x34, 0x3D, 0x85,
        ] {
            for len in 1..=8 {
                let mut bytes = vec![0u8; len];
                bytes[0] = service;
                assert_eq!(Request::new(&bytes), Err(Refused), "{bytes:02X?}");
            }
        }
    }

    #[test]
    fn extra_or_missing_bytes_are_refused() {
        let bad: [&[u8]; 14] = [
            &[],
            &[0x10],
            &[0x10, 0x03, 0x00],
            &[0x03, 0x00],
            &[0x01],
            &[0x01, 0x0C, 0x0D],
            &[0x22, 0xF1],
            &[0x22, 0xF1, 0x90, 0xF1, 0x8C],
            &[0x02, 0x0C],
            &[0x02, 0x0C, 0x01],
            &[0x06],
            &[0x06, 0x01, 0x00],
            &[0x09],
            &[0x09, 0x02, 0x01],
        ];
        for bytes in bad {
            assert_eq!(Request::new(bytes), Err(Refused), "{bytes:02X?}");
        }
    }
}
