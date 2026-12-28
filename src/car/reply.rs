//! Matches replies to requests: which message is the final answer, and what a refusal means.

use super::error::ElmError;
use super::sensors::data_length;

/// "Busy, repeat request": the unit did not do it, and may if asked again.
pub const BUSY: u8 = 0x21;

/// Words for the reasons a control unit gives when it refuses.
pub fn refusal(code: u8) -> String {
    let words = match code {
        0x10 => "general reject",
        0x11 => "service not supported",
        0x12 => "subfunction not supported",
        0x13 => "wrong message length",
        0x14 => "response too long",
        BUSY => "busy, another diagnostic tool may be talking to it",
        0x22 => "conditions not correct",
        0x25 => "a part behind the module did not answer it",
        0x31 => "not available (request out of range)",
        0x33 => "security access required",
        0x35 => "the key is wrong for this unit",
        0x36 => "locked after too many wrong keys",
        0x37 => "still locked from an earlier attempt",
        0x72 => "the unit could not store the value",
        0x78 => "response pending",
        0x7E => "subfunction not supported in this session",
        0x7F => "service not supported in this session",
        _ => "negative response",
    };
    format!("{words} (0x{code:02X})")
}

/// What units fill unused bytes of a frame with.
pub(super) const FILLER: [u8; 5] = [0x00, 0x55, 0xAA, 0xCC, 0xFF];

/// Whether there is nothing here but one of them.
pub(super) fn is_filler(bytes: &[u8]) -> bool {
    let first = bytes.first();
    first.is_none_or(|first| FILLER.contains(first) && bytes.iter().all(|byte| byte == first))
}

/// Some cars count padding into the length of a mode 01 reply (seen: a Renault
/// that appends AA to 0100). The data of standard OBD has a fixed length and comes
/// after `header` bytes, so a tail of one repeated filler byte is dropped. Any other
/// tail is left for the decoder to refuse.
fn without_filler(service: u8, header: usize, mut message: Vec<u8>) -> Vec<u8> {
    let length = |&id: &u8| match service {
        0x01 | 0x02 => data_length(id),
        // The lists of what a unit offers; the rest is as long as the unit says.
        0x06 | 0x09 if id.is_multiple_of(0x20) => Some(4),
        _ => None,
    };
    let Some(end) = message.get(1).and_then(length) else {
        return message;
    };
    let end = end.saturating_add(header);
    if message.get(end..).is_some_and(is_filler) {
        message.truncate(end);
    }
    message
}

/// Whether a request asks for the list of what a unit offers.
pub(super) fn is_offer(sent: &[u8]) -> bool {
    matches!(sent, [0x01 | 0x02 | 0x06 | 0x09, id, ..] if id.is_multiple_of(0x20))
}

/// How the answer to a request begins: the service, and the bytes after it that the unit repeats. `None`
/// for a request that is cut off.
fn beginning(sent: &[u8]) -> Option<(u8, &[u8])> {
    let (&service, asked) = sent.split_first()?;
    let repeated = match service {
        0x01 | 0x06 | 0x09 | 0x10 | 0x19 | 0x27 => 1,
        // The parameter and the number of the frame, or the identifier.
        0x02 | 0x22 | 0x2E => 2,
        _ => 0,
    };
    Some((service.wrapping_add(0x40), asked.get(..repeated)?))
}

/// Whether a message, or the first bytes of one, answers this request with something.
pub(super) fn answers(sent: &[u8], message: &[u8]) -> bool {
    let begins = |(positive, echo): (u8, &[u8])| {
        let rest = message.strip_prefix(&[positive]);
        rest.is_some_and(|rest| rest.starts_with(echo))
    };
    beginning(sent).is_some_and(begins)
}

/// Whether a message may be the answer to this request, as far as it goes.
pub(super) fn may_answer(sent: &[u8], message: &[u8]) -> bool {
    let fits = |(positive, echo): (u8, &[u8])| {
        let mut both = message.iter().zip([&[positive][..], echo].concat());
        both.all(|(is, wanted)| *is == wanted)
    };
    beginning(sent).is_some_and(fits)
}

/// The final answer in what one control unit sent for the request `sent`. Every message
/// must belong to the request; "response pending" may only come before it. "Busy" is a final answer
/// itself (ISO 14229: the unit did not do it), so nobody knows what one behind it is worth.
pub fn match_reply(sent: &[u8], messages: Vec<Vec<u8>>) -> Result<Vec<u8>, ElmError> {
    let (positive, echo) = beginning(sent).ok_or(ElmError::Mismatch)?;
    let service = positive.wrapping_sub(0x40);
    let needs_data = match service {
        0x01 | 0x02 | 0x06 | 0x09 | 0x19 | 0x22 => true,
        // The seed must come with 03; nothing comes with 04.
        0x27 => echo == [0x03],
        _ => false,
    };

    let mut answer = None;
    let mut pending = false;
    let mut busy = false;
    for message in messages {
        if answer.is_some() {
            return Err(ElmError::Mismatch);
        }
        match message[..] {
            [0x7F, about, 0x78] if about == service => pending = true,
            [0x7F, about, BUSY] if about == service => busy = true,
            [0x7F, about, code] if about == service => answer = Some(Err(ElmError::Negative(code))),
            [first, ref rest @ ..] if first == positive && rest.starts_with(echo) => {
                let is_offer = is_offer(sent);
                if needs_data && !is_offer && rest.len() == echo.len() {
                    return Err(ElmError::Empty);
                }
                let header = echo.len().saturating_add(1);
                let message = without_filler(service, header, message);
                // Whoever asks for more goes by such a list, so nothing else must pass for one.
                answer = Some(match message.len().cmp(&header.saturating_add(4)) {
                    std::cmp::Ordering::Less if is_offer => Err(ElmError::Truncated),
                    std::cmp::Ordering::Greater if is_offer => Err(ElmError::Garbled),
                    _ => Ok(message),
                });
            }
            _ => return Err(ElmError::Mismatch),
        }
    }
    if busy && answer.is_some() {
        return Err(ElmError::Contradicted);
    }
    answer.unwrap_or(Err(match (pending, busy) {
        (true, _) => ElmError::Pending,
        (false, true) => ElmError::Negative(BUSY),
        (false, false) => ElmError::Empty,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::guard::Request;
    use super::*;

    fn run(request: Request, messages: &[&[u8]]) -> Result<Vec<u8>, ElmError> {
        match_reply(
            &request.bytes(),
            messages.iter().map(|m| m.to_vec()).collect(),
        )
    }

    #[test]
    fn a_reply_must_belong_to_its_request() {
        let did = || Request::read_identifier(0xF190);
        let wrong: [&[u8]; 5] = [
            &[0x62, 0xF1, 0x8C, 0x41], // other identifier
            &[0x41, 0x0C, 0x00, 0x00], // other service
            &[0x7F, 0x10, 0x31],       // refusal of another service
            &[0x7F, 0x22],             // refusal cut off
            &[0x62, 0xF1],             // identifier cut off
        ];
        for message in wrong {
            assert_eq!(
                run(did(), &[message]),
                Err(ElmError::Mismatch),
                "{message:02X?}"
            );
        }
        let speed: &[u8] = &[0x41, 0x0D, 0x00];
        assert_eq!(
            run(Request::current_data(0x0C), &[speed]),
            Err(ElmError::Mismatch)
        );
        // one unit gives one final answer
        let answer: &[u8] = &[0x62, 0xF1, 0x90, 0x41];
        assert_eq!(run(did(), &[answer, answer]), Err(ElmError::Mismatch));
        let wait: &[u8] = &[0x7F, 0x22, 0x78];
        assert_eq!(run(did(), &[answer, wait]), Err(ElmError::Mismatch));
    }

    #[test]
    fn a_request_that_is_cut_off_has_no_answer() {
        for sent in [&[][..], &[0x22], &[0x22, 0xF1], &[0x01], &[0xFF]] {
            let answer = match_reply(sent, vec![vec![0x62, 0xF1, 0x90, 0x41]]);
            assert_eq!(answer, Err(ElmError::Mismatch), "{sent:02X?}");
        }
    }

    #[test]
    fn refusals_and_pending() {
        let did = || Request::read_identifier(0xF190);
        assert_eq!(
            run(did(), &[&[0x7F, 0x22, 0x31]]),
            Err(ElmError::Negative(0x31))
        );
        assert_eq!(run(did(), &[&[0x7F, 0x22, 0x78]]), Err(ElmError::Pending));
        let answer: &[u8] = &[0x62, 0xF1, 0x90, 0x41];
        assert_eq!(
            run(did(), &[&[0x7F, 0x22, 0x78], answer]),
            Ok(answer.to_vec())
        );
        // a short session answer is accepted
        assert!(run(Request::extended_session(), &[&[0x50, 0x03]]).is_ok());
    }

    #[test]
    fn an_answer_without_data_is_not_a_success() {
        let did = Request::read_identifier(0xF190);
        assert_eq!(run(did, &[&[0x62, 0xF1, 0x90]]), Err(ElmError::Empty));
        let rpm = Request::current_data(0x0C);
        assert_eq!(run(rpm, &[&[0x41, 0x0C]]), Err(ElmError::Empty));
        assert_eq!(run(Request::stored_codes(), &[]), Err(ElmError::Empty));
    }

    #[test]
    fn only_a_tail_of_filler_is_dropped_from_current_data() {
        let cases: [(u8, &[u8], usize); 7] = [
            (0x00, &[0x41, 0x00, 1, 2, 3, 4, 0xAA], 6),
            (0x0C, &[0x41, 0x0C, 0x1A, 0xF8, 0x55, 0x55], 4),
            (0x05, &[0x41, 0x05, 0x7B, 0x00], 3),
            (0x01, &[0x41, 0x01, 0x81, 0x07, 0x65, 0x04, 0xAA], 6),
            // not filler, mixed filler, and a parameter of unknown length
            (0x05, &[0x41, 0x05, 0x00, 0x7B], 4),
            (0x0C, &[0x41, 0x0C, 0x1A, 0xF8, 0x00, 0xAA], 6),
            (0x1C, &[0x41, 0x1C, 0x22, 0x00], 4),
        ];
        for (pid, message, length) in cases {
            let answer = run(Request::current_data(pid), &[message]).unwrap();
            assert_eq!(answer, message[..length], "{message:02X?}");
        }
    }

    /// Also in the services that say what a car kept, tested and is.
    #[test]
    fn an_answer_repeats_what_was_asked_and_loses_its_filler() {
        let frame = Request::freeze_frame(0x0C);
        let answer: &[u8] = &[0x42, 0x0C, 0x00, 0x1A, 0xF8, 0xAA];
        assert_eq!(run(frame.clone(), &[answer]).unwrap(), answer[..5]);
        for wrong in [&[0x42, 0x0C, 0x01, 0x1A, 0xF8][..], &[0x42, 0x0D, 0x00, 1]] {
            assert_eq!(run(frame.clone(), &[wrong]), Err(ElmError::Mismatch));
        }
        assert_eq!(run(frame, &[&[0x42, 0x0C, 0x00]]), Err(ElmError::Empty));
        for (request, service) in [
            (Request::test_results(0x20), 0x46),
            (Request::vehicle_info(0x20), 0x49),
        ] {
            let list = [service, 0x20, 1, 2, 3, 4, 0x55];
            assert_eq!(run(request.clone(), &[&list]).unwrap(), list[..6]);
            let other: &[u8] = &[service, 0x21, 1, 2, 3, 4];
            assert_eq!(run(request, &[other]), Err(ElmError::Mismatch));
        }
        // How long this is, the unit says itself.
        let long: &[u8] = &[0x49, 0x04, 0x01, 0x41, 0x00, 0x00];
        assert_eq!(run(Request::vehicle_info(0x04), &[long]).unwrap(), long);
    }

    #[test]
    fn the_answer_to_a_change_names_what_was_changed() {
        let write = [0x2E, 0x23, 0x27, 0x01];
        let run = |sent: &[u8], reply: &[u8]| match_reply(sent, vec![reply.to_vec()]);
        assert!(run(&write, &[0x6E, 0x23, 0x27]).is_ok());
        assert_eq!(run(&write, &[0x6E, 0x23, 0x28]), Err(ElmError::Mismatch));
        assert_eq!(
            run(&write, &[0x7F, 0x2E, 0x33]),
            Err(ElmError::Negative(0x33))
        );
        assert_eq!(run(&[0x27, 0x03], &[0x67, 0x03]), Err(ElmError::Empty));
        assert!(run(&[0x27, 0x04, 1, 2, 3, 4], &[0x67, 0x04]).is_ok());
    }
}
