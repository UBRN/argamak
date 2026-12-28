//! Fault codes of the whole car, as every car gives them. "No codes" is said only when every unit
//! that is known to be there gave a complete, empty list, and gave it twice.

use super::report::Open;
use super::standard::{ENGINE_SILENT, Obd, Tries};
use crate::car::{
    Answers, BETWEEN_READINGS, Config, ENGINE, Elm, ElmError, Heard, MOST_READINGS, Memory,
    Readings, Request, Stray,
};
use crate::common::{Instant, Source};
use crate::knowledge::CanId;
use crate::link::Transport;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub struct CodeList {
    /// Whether every control unit gave a complete list, the same in two readings.
    pub ok: bool,
    /// Codes that more than one reading gave. An empty list means that no unit has a code. `null` when
    /// nothing is known; when `ok` is false, a list here is incomplete.
    pub codes: Option<Vec<String>>,
    /// Codes that came, but not in two readings. They may be there, and are no reason to believe the list.
    pub seen_once: Vec<String>,
    /// How often the list was read.
    pub readings: usize,
    /// Which units are missing from the list and why.
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Faults {
    pub source: Source,
    pub profile: String,
    pub stored: CodeList,
    pub pending: CodeList,
    pub permanent: CodeList,
    pub notes: Vec<String>,
}

/// Why a longer command has nothing yet about a part of it.
pub(super) const NOT_YET: &str = "the reading did not get this far";

/// How the codes in `seen_once` are spoken of. One of them may have come outside of every reading, so this
/// does not say that one had it.
pub const SEEN_ONCE: &str = "seen, though not in two readings";

/// One of the three lists, and what came each time it was read.
struct List {
    request: Request,
    rounds: Vec<Round>,
}

/// What came once.
struct Round {
    /// Whether the request went out at all: a connection that is lost and a setting that fails before it
    /// are errors too, and no readings.
    sent: bool,
    reply: Result<Answers, ElmError>,
}

impl List {
    fn new(request: Request) -> List {
        List {
            request,
            rounds: Vec::new(),
        }
    }

    fn read(&mut self, elm: &mut Elm) {
        let before = elm.requests();
        let reply = elm.request(&self.request);
        let sent = elm.requests() > before;
        // That something was not sent counts only as long as there is nothing else to say.
        if sent {
            self.rounds.retain(|round| round.sent);
        }
        if sent || self.rounds.is_empty() {
            self.rounds.push(Round { sent, reply });
        }
    }

    fn readings(&self, unit: CanId, strays: &[Stray]) -> Readings<String> {
        let answer = |round: &Round| match &round.reply {
            Err(e) => Err(e.to_string()),
            Ok(answers) => match answers.get(&unit) {
                None => Err(SILENT.to_owned()),
                Some(answer) => answer.clone().map_err(|e| e.to_string()),
            },
        };
        let strays = strays.iter().filter(|s| s.may_be(&self.request, unit));
        let strays: Vec<&Stray> = strays.collect();
        let answers = self.rounds.iter().map(answer).collect();
        Readings::new(unit, answers, self.sent(), &strays)
    }

    fn sent(&self) -> usize {
        self.rounds.iter().filter(|round| round.sent).count()
    }

    fn wants_more(&self, units: &BTreeSet<CanId>) -> bool {
        let mut units = units.iter();
        units.any(|unit| self.readings(*unit, &[]).wants_more())
    }

    fn is_silent(&self) -> bool {
        let mut rounds = self.rounds.iter();
        !self.rounds.is_empty() && rounds.all(|round| matches!(round.reply, Err(ElmError::NoData)))
    }
}

const SILENT: &str = "did not answer";

pub fn faults(config: &Config, transport: Box<dyn Transport>) -> Result<Faults, String> {
    let mut link = Some(transport);
    let mut open = || {
        link.take()
            .ok_or_else(|| "there is one connection only".to_owned())
    };
    let memory = Memory::default();
    let mut lists = Lists::new(config, &memory);
    lists.read(&mut open);
    lists.judged(&memory.heard())
}

/// The three lists as they were read, or not yet. What they are worth depends on everything that the command
/// hears, so a longer command judges them again whenever it gives or keeps something.
pub(super) struct Lists<'a> {
    config: &'a Config,
    memory: Memory,
    source: Source,
    lists: [List; 3],
    /// Why nobody has asked for them.
    untried: Option<String>,
    /// Why there was no connection at first, or why one ended too early.
    broke: Option<String>,
    /// How the last tries to connect went, for what is read behind the lists.
    pub tries: Tries,
    /// How many stored codes each unit counts beside its warning light, as far as it was asked for that.
    pub counts: BTreeMap<CanId, u8>,
    /// What went wrong behind the last answer, as [`Elm::end`] says it.
    ended: Option<String>,
    /// Why there was no connection for a reading that was still wanted.
    unmade: Option<String>,
}

impl<'a> Lists<'a> {
    pub fn new(config: &'a Config, memory: &Memory) -> Lists<'a> {
        Lists {
            config,
            memory: memory.clone(),
            source: config.target.source(),
            lists: [
                Request::stored_codes(),
                Request::pending_codes(),
                Request::permanent_codes(),
            ]
            .map(List::new),
            untried: Some(NOT_YET.into()),
            broke: None,
            tries: Tries::default(),
            counts: BTreeMap::new(),
            ended: None,
            unmade: None,
        }
    }

    /// Notes why they are not asked for. What came out of turn is judged all the same.
    pub fn leave_out(&mut self, why: String) {
        self.untried = Some(why);
    }

    /// Reads them over several connections, as far as `open` gives another one for one that broke.
    ///
    /// The three lists are read one after the other and then all again, so that a late answer to one of them
    /// meets a question for another one and is noticed.
    pub fn read(&mut self, open: Open) {
        self.untried = None;
        let (config, memory) = (self.config, self.memory.clone());
        let mut here: Option<Obd> = None;
        let mut asked: Option<Instant> = None;
        let (mut round, mut failed) = (0, false);
        while round < MOST_READINGS {
            let connect = || -> Result<Obd, String> {
                let mut obd = self.tries.connect(config, &mut *open, &memory)?;
                // A new connection is no reason to ask again any sooner.
                let rest = asked.map_or(BETWEEN_READINGS, |asked| asked.elapsed());
                let rest = BETWEEN_READINGS.saturating_sub(rest);
                obd.elm.listen(rest).map_err(|e| e.to_string())?;
                Ok(obd)
            };
            let mut obd = match here.take().map_or_else(connect, Ok) {
                Ok(obd) => obd,
                Err(reason) => {
                    self.broke.get_or_insert_with(|| reason.clone());
                    if failed {
                        self.unmade = Some(reason);
                        break;
                    }
                    failed = true;
                    continue;
                }
            };
            self.source = obd.elm.source();
            let units = self.units();
            for list in &mut self.lists {
                if round < 2 || list.wants_more(&units) {
                    list.read(&mut obd.elm);
                }
            }
            asked = Some(Instant::now());
            round = round.saturating_add(1);
            let units = self.units();
            let more = round < 2 || self.lists.iter().any(|list| list.wants_more(&units));
            if !more || round == MOST_READINGS {
                self.ended = obd.elm.end();
                break;
            }
            // An error has given the connection up, and the next round needs another one.
            drop(obd.elm.listen(BETWEEN_READINGS));
            match obd.elm.lost().map(str::to_owned) {
                Some(cause) => drop(self.broke.get_or_insert(cause)),
                None => here = Some(obd),
            }
        }
    }

    /// Everybody who has to be in every list, as far as it is known. No list is complete without the engine
    /// unit.
    fn units(&self) -> BTreeSet<CanId> {
        let mut units = self.memory.units();
        units.insert(ENGINE);
        units
    }

    /// What they say after everything that was `heard`. An error means that nothing at all is known.
    pub fn judged(&self, heard: &Heard) -> Result<Faults, String> {
        let [stored, pending, mut permanent] =
            self.lists.each_ref().map(|list| self.judge(list, heard));
        // Without a single reading only what came out of turn can say something.
        let unread = self.lists.iter().all(|list| list.rounds.is_empty());
        let nothing = [&stored, &pending, &permanent]
            .iter()
            .all(|list| list.seen_once.is_empty());
        let why = self.untried.as_ref().or(self.broke.as_ref());
        if let Some(reason) = why.filter(|_| unread && nothing) {
            return Err(reason.clone());
        }
        let [.., last] = &self.lists;
        if let Some(reason) = permanent.reason.as_mut().filter(|_| last.is_silent()) {
            reason.push_str(
                "; many cars do not give permanent codes. Whether there are any is not known",
            );
        }
        let mut notes = self.config.notes(self.source);
        if !heard.units.contains(&ENGINE) {
            notes.push(ENGINE_SILENT.into());
        }
        notes.extend(heard.notes.iter().cloned());
        Ok(Faults {
            source: self.source,
            profile: self.config.profile.id.clone(),
            stored,
            pending,
            permanent,
            notes,
        })
    }

    /// Judges one list against every unit and with everything that was heard.
    fn judge(&self, list: &List, heard: &Heard) -> CodeList {
        let strays = &heard.strays;
        let (mut codes, mut seen_once) = (Vec::new(), Vec::new());
        let mut problems = Vec::new();
        // Who gave such a list out of turn has something to say about it, whoever else is there.
        let said = strays.iter().filter_map(|stray| {
            let unit = stray.from().filter(|_| !stray.message().is_empty())?;
            stray.may_be(&list.request, unit).then_some(unit)
        });
        let units = heard.units.iter().copied().chain([ENGINE]);
        let units: BTreeSet<CanId> = units.chain(said).collect();
        for &unit in &units {
            let readings = list.readings(unit, strays);
            let mut judged = readings.judged();
            let counted = self.counts.get(&unit).map(|count| usize::from(*count));
            let counted = counted.filter(|_| list.request == Request::stored_codes());
            if let (None, Some(length), Some(count)) = (&judged.reason, readings.length(), counted)
                && length != count
            {
                judged.reason = Some(format!(
                    "its list and what it counts beside its warning light do not fit together: {length} \
                     and {count} codes"
                ));
            }
            codes.extend(judged.codes);
            seen_once.extend(judged.seen_once);
            problems.extend(judged.reason.map(|reason| match reason == SILENT {
                true => format!("control unit {unit} {SILENT}"),
                false => format!("control unit {unit}: {reason}"),
            }));
        }
        let each_once = |codes: Vec<String>, without: &[String]| {
            let mut found: Vec<String> = Vec::new();
            for code in codes {
                if !without.contains(&code) && !found.contains(&code) {
                    found.push(code);
                }
            }
            found
        };
        let broke = self.broke.as_deref();
        if list.rounds.is_empty() {
            let cause = broke.unwrap_or("there was no connection").to_owned();
            let dead = || ElmError::Dead(cause).to_string();
            problems = vec![self.untried.clone().unwrap_or_else(dead)];
        }
        let codes = each_once(codes, &[]);
        let ok = problems.is_empty() && self.ended.is_none();
        // What went wrong with every unit at once is said once.
        let errors = list.rounds.iter().map(|round| round.reply.as_ref().err());
        let of_all: Option<Vec<&ElmError>> = errors.collect();
        let explain = |e: &&ElmError| self.config.explain_later(self.source, e);
        let of_all = of_all.and_then(|errors| errors.first().map(explain));
        let readings = list.sent();
        let mut reasons: Vec<String> = match of_all {
            Some(reason) => vec![reason],
            None => problems,
        };
        let which = match readings {
            1 => Some("second"),
            2 if self.unmade.is_some() && list.wants_more(&units) => Some("third"),
            _ => None,
        };
        if let (Some(cause), Some(which), false) = (broke, which, reasons.is_empty()) {
            let unmade = self.unmade.iter().filter(|why| *why != cause);
            let unmade: String = unmade.map(|why| format!(", and then {why}")).collect();
            reasons.push(format!("there was no {which} reading: {cause}{unmade}"));
        }
        reasons.extend(self.ended.clone());
        let reason = (!reasons.is_empty()).then(|| reasons.join("; "));
        CodeList {
            ok,
            seen_once: each_once(seen_once, &codes),
            readings,
            codes: (ok || !codes.is_empty()).then_some(codes),
            reason,
        }
    }
}
