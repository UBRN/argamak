//! What the program read, held against the second reading of the same frames: each answer alone, and then all
//! of one car in a row, since a connection remembers how a unit fills its frames.

use super::data::{Asked, Record};
use super::isotp::{self, Answer, codes};
use super::replay::{Talk, list};
use argamak::car::{Answers, ElmError, Request, decode_codes, decode_module_codes};
use argamak::knowledge::CanId;
use std::collections::BTreeMap;

/// How often something was seen, and the first records with it.
#[derive(Default)]
pub struct Tally(BTreeMap<String, (usize, Vec<String>)>);

impl Tally {
    fn add(&mut self, what: impl Into<String>, id: &str) {
        let (count, ids) = self.0.entry(what.into()).or_default();
        *count += 1;
        if ids.len() < 3 {
            ids.push(id.to_owned());
        }
    }

    pub fn print(&self, title: &str) {
        println!("\n== {title}");
        for (what, (count, ids)) in &self.0 {
            println!("{count:>6}  {what}  [{}]", ids.join(", "));
        }
    }
}

type Read = Result<Vec<u8>, ElmError>;
type There = Result<Answer, &'static str>;

/// What is asked on one connection: of one car, by one way of asking, and answered by the same units.
type Row = ((String, String, String), Asked, Vec<CanId>);

/// One request with what was shown for it, and what each reading makes of that.
struct Exchange {
    id: String,
    asked: Asked,
    request: Request,
    lines: Vec<String>,
    there: BTreeMap<CanId, There>,
    alone: Result<Answers, ElmError>,
}

#[derive(Default)]
pub struct Results {
    pub left_out: Tally,
    pub alone: Tally,
    pub in_a_row: Tally,
    pub lists: Tally,
    /// A value, a refusal or a list that is not there.
    pub wrong: Vec<String>,
    /// Answers that are read alone and were asked for again behind others of the same car.
    pub asked_again: usize,
    /// Those of them that are refused then.
    pub lost: usize,
    exchanges: BTreeMap<Row, Vec<Exchange>>,
}

/// What of an answer of one unit the program gave.
fn of(answers: &Result<Answers, ElmError>, unit: CanId) -> Read {
    let answers = answers.as_ref().map_err(Clone::clone)?;
    let answer = answers.get(&unit).cloned();
    answer.unwrap_or(Err(ElmError::NoData))
}

/// Without what an error holds, which may be more than is to be printed.
fn name(error: &ElmError) -> String {
    let name = format!("{error:?}");
    name.split(['(', ' ']).next().unwrap_or_default().to_owned()
}

/// Some units count the filler of a standard answer into its length.
fn is_filler(rest: &[u8]) -> bool {
    let filled = |with: &u8| rest.iter().all(|byte| byte == with);
    !rest.is_empty() && [0x00, 0x55, 0xAA, 0xCC, 0xFF].iter().any(filled)
}

/// What to say about it, and whether the program gave something that is not there.
fn verdict(request: &[u8], read: &Read, there: &There) -> (String, bool) {
    let what = match there {
        Ok(Answer::Positive(_)) => "a whole answer",
        Ok(Answer::Negative(_)) => "a refusal",
        Ok(Answer::Pending) => "'please wait' only",
        Ok(Answer::Misfit) => "answers that do not fit",
        Ok(Answer::Nothing) => "no frame of it",
        Err(why) => why,
    };
    match (read, there) {
        (Ok(a), Ok(Answer::Positive(b))) if a == b => ("the same value".into(), false),
        (Ok(a), Ok(Answer::Positive(b)))
            if matches!(request[0], 1 | 2 | 6 | 9)
                && b.strip_prefix(&a[..]).is_some_and(is_filler) =>
        {
            ("the same value without its filler".into(), false)
        }
        (Err(ElmError::Negative(a)), Ok(Answer::Negative(b))) if a == b => {
            ("the same refusal".into(), false)
        }
        (Ok(_) | Err(ElmError::Negative(_)), _) => (format!("WRONG, there is {what}"), true),
        (Err(e), _) => (format!("no value, {}: {what}", name(e)), false),
    }
}

impl Results {
    pub fn record(&mut self, record: &Record) {
        if !matches!(record.transport.as_deref(), Some("elm327" | "candump")) {
            return self.left_out.add("no frames of a bus", &record.id);
        }
        let request = match record.request() {
            Ok(request) => request,
            Err(why) => return self.left_out.add(why, &record.id),
        };
        let shown = record.shown();
        let Some(asked) = record.asked(&shown.frames) else {
            return self.left_out.add("nobody knows who was asked", &record.id);
        };
        let addressed = asked.only().filter(|_| matches!(asked, Asked::Address(_)));
        let sent = isotp::messages(&shown.frames, addressed);
        let units: Vec<CanId> = sent.keys().copied().collect();
        let answer = |unit: &CanId| match sent.get(unit) {
            Some(Ok(messages)) => Ok(isotp::answer(&request.bytes(), messages)),
            Some(Err(why)) => Err(*why),
            None => Ok(Answer::Nothing),
        };
        let mut wanted = asked.only().map_or(units.clone(), |unit| vec![unit]);
        if wanted.is_empty() {
            wanted.push(CanId::standard(0x7E8));
        }
        let there: BTreeMap<CanId, There> = wanted.iter().map(|u| (*u, answer(u))).collect();
        let alone = Talk::new(asked).ask(&request, &shown.lines);
        for (unit, there) in &there {
            let read = of(&alone, *unit);
            let (what, is_wrong) = verdict(&request.bytes(), &read, there);
            let beside = match asked.only().is_some() && units.iter().any(|one| one != unit) {
                true => ", beside another unit",
                false => "",
            };
            self.alone.add(format!("{what}{beside}"), &record.id);
            if is_wrong {
                self.wrong.push(format!("{} alone: {what}", record.id));
            }
            if let Ok(message) = &read {
                self.codes(&record.id, message);
            }
        }
        if let Ok(all) = &alone
            && all.keys().any(|unit| !there.contains_key(unit))
        {
            self.wrong
                .push(format!("{}: a unit that said nothing", record.id));
        }
        if request.bytes().starts_with(&[0x19]) {
            self.list(&record.id, asked, &shown.lines, &there);
        }
        let row = (record.conversation(), asked, units);
        self.exchanges.entry(row).or_default().push(Exchange {
            id: record.id.clone(),
            asked,
            request,
            lines: shown.lines,
            there,
            alone,
        });
    }

    /// Whether the program sees the same codes in a list.
    fn codes(&mut self, id: &str, message: &[u8]) {
        let read = match message[0] {
            0x59 => decode_module_codes(message).map(|(_, codes)| {
                let codes = codes.into_iter();
                codes
                    .map(|one| format!("{} {}", one.code, one.status))
                    .collect()
            }),
            0x43 | 0x47 | 0x4A => decode_codes(message),
            _ => return,
        };
        let same = match (&read, codes(message)) {
            (Ok(read), Some(own)) => *read == own,
            (Ok(_), None) => false,
            (Err(_), _) => true,
        };
        let what = match &read {
            Ok(codes) if codes.is_empty() => "a list without codes".to_owned(),
            Ok(_) => "a list with codes".to_owned(),
            Err(e) => format!("no list, {}", name(e)),
        };
        self.lists.add(what, id);
        if !same {
            self.wrong.push(format!("{id}: other codes"));
        }
    }

    /// Whether the command for one module gives the codes that are there when both readings are the same.
    fn list(&mut self, id: &str, asked: Asked, lines: &[String], there: &BTreeMap<CanId, There>) {
        let Some((counts, given)) = list(asked, lines) else {
            return self
                .lists
                .add("the command gives no list of the module", id);
        };
        let own = there.values().find_map(|there| match there {
            Ok(Answer::Positive(message)) => codes(message),
            _ => None,
        });
        // Asked for were those that are active or stored.
        let wanted = own.map(|mut own| {
            own.retain(|code| u8::from_str_radix(&code[code.len() - 2..], 16).unwrap() & 9 != 0);
            own.sort();
            own.dedup();
            own.len()
        });
        let what = match (counts, given) {
            (true, 0) => "the command says that there are no codes",
            (true, _) => "the command gives a whole list",
            (false, _) => "the command gives a list that does not count",
        };
        self.lists.add(what, id);
        if counts && wanted != Some(given) {
            self.wrong.push(format!("{id}: {what}, and that is not so"));
        }
    }

    /// Asks everything of one car once more on one connection, and then again, so that every answer comes
    /// behind every other.
    pub fn in_a_row(&mut self) {
        for all in self.exchanges.values() {
            let mut talk = Talk::new(all[0].asked);
            for one in all.iter().chain(all) {
                let answers = talk.ask(&one.request, &one.lines);
                for (unit, there) in &one.there {
                    let (alone, now) = (of(&one.alone, *unit), of(&answers, *unit));
                    let is_answer =
                        |read: &Read| matches!(read, Ok(_) | Err(ElmError::Negative(_)));
                    self.asked_again += usize::from(is_answer(&alone));
                    if alone == now {
                        self.in_a_row.add("the same as alone", &one.id);
                        continue;
                    }
                    let (what, is_wrong) = verdict(&one.request.bytes(), &now, there);
                    if is_wrong {
                        self.wrong.push(format!("{} in a row: {what}", one.id));
                    }
                    let lost = is_answer(&alone) && !is_answer(&now);
                    self.lost += usize::from(lost);
                    let change = if lost { "lost" } else { "changed" };
                    self.in_a_row.add(format!("{change}: {what}"), &one.id);
                }
                if talk.is_over() {
                    self.in_a_row.add("a new connection behind this", &one.id);
                    talk = Talk::new(one.asked);
                }
            }
        }
    }
}
