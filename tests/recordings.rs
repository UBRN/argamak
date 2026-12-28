//! The program's reading code over real recorded exchanges, held against a second reading that was written
//! from the standards alone. The records are not here: they belong to others and may hold identity data. The
//! last test looks at a folder that ARGAMAK_RECORDINGS names, and is skipped without it. It prints counts and
//! names of records, never a byte of one. The others try the comparison itself on made-up records.

mod recorded;

use argamak::car::ENGINE;
use argamak::knowledge::CanId;
use recorded::compare::Results;
use recorded::data::{Asked, Record, load};
use recorded::isotp::{Answer, answer, messages};

fn record(request: &str, unit: &[(&str, &str)], lines: &[&str]) -> Record {
    let text = |name: &str| {
        unit.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| (*v).to_owned())
    };
    Record {
        id: "made-up-00001".into(),
        transport: Some("elm327".into()),
        request: Some(request.into()),
        unit_address: text("address"),
        tx: text("tx"),
        rx: text("rx"),
        lines: Some(lines.iter().map(|line| (*line).to_owned()).collect()),
        ..Record::default()
    }
}

const BMW: &[(&str, &str)] = &[("address", "12")];
const PSA: &[(&str, &str)] = &[("tx", "752"), ("rx", "652")];

#[test]
fn a_record_says_who_was_asked_and_how_its_frames_begin() {
    let value = vec![0x62, 0xF1, 0x50, 0x11];
    let engine = vec![0x41, 0x0C, 0x1A, 0xF8];
    let unit = |id| Asked::Unit(CanId::standard(id));
    for (one, asked, message) in [
        (
            record("22F150", PSA, &["652 04 62 F1 50 11 00 00 00"]),
            Some(unit(0x652)),
            &value,
        ),
        (
            record("22F150", BMW, &["612F10462F150110000"]),
            Some(Asked::Address(0x12)),
            &value,
        ),
        (
            record("010C1", &[], &["7E804410C1AF8"]),
            Some(Asked::Car),
            &engine,
        ),
        (
            record("010C", &[("tx", "7E0"), ("rx", "7E8")], &["7E804410C1AF8"]),
            Some(Asked::Car),
            &engine,
        ),
        // Named in both ways, and the two do not fit together.
        (
            record(
                "22F150",
                &[("address", "12"), ("tx", "6F1"), ("rx", "612")],
                &["612F10462F150110000"],
            ),
            Some(Asked::Address(0x12)),
            &value,
        ),
        (
            record(
                "22F150",
                &[("address", "18"), ("tx", "6F1"), ("rx", "612")],
                &["612F10462F150110000"],
            ),
            None,
            &value,
        ),
        // Nobody says whose this is.
        (
            record("22F150", &[], &["612 F1 04 62 F1 50 11 00 00"]),
            None,
            &value,
        ),
    ] {
        let shown = one.shown();
        assert_eq!(one.asked(&shown.frames), asked);
        let Some(asked) = asked else { continue };
        let own = asked.only().unwrap_or(ENGINE);
        let addressed = matches!(asked, Asked::Address(_)).then_some(own);
        let read = messages(&shown.frames, addressed);
        let request = one.request().unwrap().bytes();
        let there = answer(&request, read[&own].as_ref().unwrap());
        assert_eq!(there, Answer::Positive(message.clone()));
    }
}

/// Two tools wrote down what went over the link piece by piece, with its times.
#[test]
fn what_a_tool_put_around_the_lines_is_taken_off() {
    let quoted = [
        r#"2026-01-01T00:00:00Z TX "22F150""#,
        r#"2026-01-01T00:00:01Z RX "652 04 62 F1 ""#,
        r#"2026-01-01T00:00:01Z RX "50 11 00 00 00 \r\r>""#,
    ];
    let directed = [
        r"    1.886  >   22F150\r",
        r"    2.046  <   SEARCHING...\r652 04 62 ",
        r"    2.050  <   F1 50 11 00 00 00 \r\r",
    ];
    for lines in [&quoted[..], &directed] {
        let shown = record("22F150", PSA, lines).shown();
        let frames: Vec<String> = shown.frames.iter().map(|frame| frame.line()).collect();
        assert_eq!(frames, ["652 04 62 F1 50 11 00 00 00"], "{lines:?}");
        let mut results = Results::default();
        results.record(&record("22F150", PSA, lines));
        assert!(results.wrong.is_empty(), "{:?}", results.wrong);
    }
}

/// How many answers are lost only because of the others of the same car.
fn lost(unit: &[(&str, &str)], answers: &[(&str, &[&str])]) -> usize {
    let mut results = Results::default();
    for (request, lines) in answers {
        results.record(&record(request, unit, lines));
    }
    results.in_a_row();
    assert!(results.wrong.is_empty(), "{:?}", results.wrong);
    results.lost
}

/// The memory of how a unit fills its frames, one for each kind of frame. Asked twice in a row, so the order
/// of the records does not matter.
#[test]
fn an_answer_that_is_lost_behind_others_is_counted() {
    let filled = ("22F150", &["612F10462F150110000"][..]);
    let cut = ("22F18C", &["612F10462F18C20"][..]);
    let long_filled = (
        "22F101",
        &["612F1100862F1010203", "612F121040506000000"][..],
    );
    let long_cut = ("22F102", &["612F1100862F1020203", "612F121040520"][..]);
    assert_eq!(lost(BMW, &[cut, long_cut]), 0);
    assert_eq!(lost(BMW, &[filled, long_cut]), 0);
    assert_eq!(lost(BMW, &[long_filled, cut]), 0);
    assert_eq!(lost(BMW, &[filled, cut]), 2);
    assert_eq!(lost(BMW, &[cut, filled]), 1);
    assert_eq!(lost(BMW, &[long_filled, long_cut]), 2);
}

/// Two files may number their records alike and name the same car.
#[test]
fn records_of_two_files_are_not_put_in_a_row() {
    let folder = tempfile::tempdir().unwrap();
    for (name, id, request, line) in [
        ("one", "1", "22F150", "612F10462F150110000"),
        ("two", "2", "22F18C", "612F10462F18C20"),
    ] {
        let text = format!(
            r#"{{"id":"{id}","transport":"elm327","request":"{request}","unit_address":"12","lines":["{line}"]}}"#
        );
        std::fs::write(folder.path().join(format!("{name}.jsonl")), text).unwrap();
    }
    let (records, _) = load(folder.path());
    let mut results = Results::default();
    records.iter().for_each(|record| results.record(record));
    results.in_a_row();
    assert_eq!((results.asked_again, results.lost), (4, 0));
}

#[test]
fn a_list_is_held_against_what_the_command_says() {
    let code = &["612F110075902FF9003", "612F121550800000000"][..];
    let empty = &["612F1035902FF000000"][..];
    for lines in [code, empty, &["612F110075902FF9003"], &["NO DATA"]] {
        assert_eq!(lost(BMW, &[("190209", lines), ("1902FF", lines)]), 0);
    }
}

#[test]
fn real_recorded_answers_are_read_as_they_were_sent() {
    let Some(folder) = std::env::var_os("ARGAMAK_RECORDINGS") else {
        println!("skipped: ARGAMAK_RECORDINGS names no folder");
        return;
    };
    let (records, incomplete) = load(folder.as_ref());
    assert!(!records.is_empty(), "no record in the folder");
    let mut results = Results::default();
    for record in &records {
        results.record(record);
    }
    results.in_a_row();
    println!("records: {}, incomplete lines: {incomplete}", records.len());
    results.left_out.print("left out");
    results.alone.print("each answer alone");
    results.lists.print("lists of fault codes");
    results
        .in_a_row
        .print("twice in a row with the others of its car");
    println!("\n== wrong: {}", results.wrong.len());
    for line in results.wrong.iter().take(60) {
        println!("{line}");
    }
    assert!(results.wrong.is_empty());
    // Not none: where several cars of one year stand in one file, a unit seems to fill its frames only
    // sometimes, and then a cut one is refused.
    let (lost, again) = (results.lost, results.asked_again);
    println!("lost behind others: {lost} of {again}");
    assert!(lost * 100 < again, "answers are lost behind others");
}
