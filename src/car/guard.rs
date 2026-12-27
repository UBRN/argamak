//! The only place where a request for the car can be made. It is an allowlist.

/// The status bits asked for with service 19 02: test failed now (01) and
/// confirmed, that is stored (08).
pub const FAULT_MASK: u8 = 0x09;

/// A request that passed the guard. The bytes are private: `new` is the only way in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request(Vec<u8>);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("refused by the read-only guard")]
pub struct Refused;

impl Request {
    /// The allowlist. It holds only what an operation uses.
    pub fn new(bytes: &[u8]) -> Result<Request, Refused> {
        let allowed = matches!(
            bytes,
            // stored, pending and permanent fault codes
            [0x03 | 0x07 | 0x0A]
                // current data, one parameter at a time
                | [0x01, _]
                // read one data identifier
                | [0x22, _, _]
                // fault codes of one module that are active now or stored
                | [0x19, 0x02, FAULT_MASK]
                // default or extended session
                | [0x10, 0x01 | 0x03]
        );
        if allowed {
            Ok(Request(bytes.to_vec()))
        } else {
            Err(Refused)
        }
    }

    fn known(bytes: &[u8]) -> Request {
        Request::new(bytes).expect("a fixed request shape is on the allowlist")
    }

    pub fn current_data(pid: u8) -> Request {
        Request::known(&[0x01, pid])
    }

    pub fn stored_codes() -> Request {
        Request::known(&[0x03])
    }

    pub fn pending_codes() -> Request {
        Request::known(&[0x07])
    }

    pub fn permanent_codes() -> Request {
        Request::known(&[0x0A])
    }

    pub fn read_identifier(did: u16) -> Request {
        let [high, low] = did.to_be_bytes();
        Request::known(&[0x22, high, low])
    }

    pub fn module_codes() -> Request {
        Request::known(&[0x19, 0x02, FAULT_MASK])
    }

    pub fn default_session() -> Request {
        Request::known(&[0x10, 0x01])
    }

    pub fn extended_session() -> Request {
        Request::known(&[0x10, 0x03])
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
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
                if Request::new(&bytes).is_ok() {
                    passed.insert(service);
                }
            }
        }
        let allowed = [0x01, 0x03, 0x07, 0x0A, 0x10, 0x19, 0x22];
        assert_eq!(passed, BTreeSet::from(allowed));
    }

    #[test]
    fn only_default_and_extended_sessions_pass_and_no_tester_present() {
        for sub in 0..=255u8 {
            let session = Request::new(&[0x10, sub]).is_ok();
            assert_eq!(session, sub == 0x01 || sub == 0x03, "10 {sub:02X}");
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

    #[test]
    fn extra_or_missing_bytes_are_refused() {
        let bad: [&[u8]; 8] = [
            &[],
            &[0x10],
            &[0x10, 0x03, 0x00],
            &[0x03, 0x00],
            &[0x01],
            &[0x01, 0x0C, 0x0D],
            &[0x22, 0xF1],
            &[0x22, 0xF1, 0x90, 0xF1, 0x8C],
        ];
        for bytes in bad {
            assert_eq!(Request::new(bytes), Err(Refused), "{bytes:02X?}");
        }
    }
}
