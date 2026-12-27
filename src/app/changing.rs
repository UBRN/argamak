//! The commands that plan and make changes. Planning is open to everybody; the others need a person
//! at a terminal.

use super::Start;
use super::change_text::{self, Settled, Snapshots};
use super::cli::print;
use super::terminal::Person;
use crate::change::{
    Change, DISMISS_PHRASE, LIMITS, PlanView, Workshop, closing_phrase, recovery_phrase,
};
use crate::common::{ZoneId, parse_zone_id};
use std::collections::BTreeSet;

fn zone_id(text: &str) -> Result<ZoneId, String> {
    parse_zone_id(text).ok_or_else(|| "a zone id is four hex digits, like 2327".into())
}

/// A person at a terminal and an open store, for the commands that change something.
fn with_person(start: Start) -> Result<(Person, Workshop), String> {
    // A real adapter needs the explanation whoever asks.
    start.config.target.takes_changes()?;
    let person = Person::at_terminal()?;
    Ok((person, workshop(start)?))
}

fn workshop(start: Start) -> Result<Workshop, String> {
    // Before anything else, so that nobody is asked for a store that will not be used.
    start.config.target.takes_changes()?;
    let store = start.store.ok_or(
        "there is no place for snapshots: the home directory is not known. Name one with --store",
    )?;
    Workshop::open(start.config, &store)
}

/// Plans one change. Also what the MCP tool does.
pub fn create_plan(
    start: Start,
    module: &str,
    zone: &str,
    setting: &str,
    value: &str,
) -> Result<PlanView, String> {
    let change = Change {
        zone: zone_id(zone)?,
        field: setting.to_owned(),
        choice: value.to_owned(),
    };
    workshop(start)?.plan(module, &change)
}

pub fn show_plan(start: Start, name: &str) -> Result<PlanView, String> {
    workshop(start)?.show(name)
}

pub fn plan_restore(
    start: Start,
    module: &str,
    zone: &str,
    from: &str,
) -> Result<PlanView, String> {
    let zone = zone_id(zone)?;
    let mut shop = workshop(start)?;
    if from.contains(['/', '\\']) || from.ends_with(".json") {
        return Err(
            "name a snapshot, not a file: `argamak restore` lists them. A file made by `backup` \
             has no serial number in it, so nobody can tell whether it is from this unit"
                .into(),
        );
    }
    shop.plan_restore(module, zone, from)
}

/// Shows the plan and what cannot be promised, and asks for the phrase.
fn approve(person: &Person) -> impl FnMut(&PlanView) -> Option<String> {
    |plan| {
        person.tell(&change_text::before(plan));
        person.tell(LIMITS);
        person.ask(&plan.phrase)
    }
}

pub fn apply(start: Start, json: bool, plan: &str) -> Result<bool, String> {
    let (person, mut shop) = with_person(start)?;
    let done = shop.apply(plan, &mut approve(&person))?;
    print(json, &done, change_text::applied)
}

pub fn undo(start: Start, json: bool) -> Result<bool, String> {
    let (person, mut shop) = with_person(start)?;
    let done = shop.undo(&mut approve(&person))?;
    print(json, &done, change_text::applied)
}

/// Without a name: which snapshots there are.
pub fn restore(start: Start, json: bool, snapshot: Option<&str>) -> Result<bool, String> {
    let Some(snapshot) = snapshot else {
        let source = start.config.target.source();
        let shop = workshop(start)?;
        let list = Snapshots {
            source,
            snapshots: shop.snapshots()?,
            damaged: shop.damaged_snapshots()?,
        };
        return print(json, &list, change_text::snapshots);
    };
    let (person, mut shop) = with_person(start)?;
    let mut show = |found: &_| person.tell(&change_text::differences(found));
    let done = shop.restore(snapshot, &mut show, &mut approve(&person))?;
    print(json, &done, change_text::restored)
}

pub fn recover(start: Start, json: bool, accept: &[String]) -> Result<bool, String> {
    let source = start.config.target.source();
    let accepted: Result<BTreeSet<ZoneId>, String> = accept.iter().map(|z| zone_id(z)).collect();
    let accepted = accepted?;
    let (person, mut shop) = with_person(start)?;
    let mut settled = Settled {
        source,
        state: "nothing open",
        zone: None,
        text: "no change is open".into(),
        notes: Vec::new(),
    };
    settle_change(&person, &mut shop, &accepted, &mut settled)?;
    // What was settled is on disk by now, so it is told whatever happens to the rest.
    let rest = close_damaged_lines(&person, &mut shop, &mut settled);
    let whole = rest.is_ok();
    settled.notes.extend(rest.err());
    let printed = print(json, &settled, change_text::settled)?;
    Ok(printed && whole)
}

fn settle_change(
    person: &Person,
    shop: &mut Workshop,
    accepted: &BTreeSet<ZoneId>,
    settled: &mut Settled,
) -> Result<(), String> {
    let Some(open) = shop.open_change()? else {
        return Ok(());
    };
    person.tell(&change_text::open_change(&open));
    let typed = ask(person, &recovery_phrase(open.zone_id, accepted))?;
    match shop.recover(accepted, &typed) {
        Ok(done) => {
            (settled.state, settled.text) = (done.state, done.text);
            settled.notes = done.notes;
        }
        // It was looked at and nothing can prove it, so a person may close it on their own word.
        Err(reason) if shop.needs_a_word()? => {
            person.tell(&reason);
            let typed = ask(person, &closing_phrase(open.zone_id))?;
            settled.notes = shop.close_unknown(&typed)?;
            settled.state = "closed without proof";
            settled.text = "the change was closed without proof of what the unit holds".into();
        }
        Err(reason) => return Err(reason),
    }
    settled.zone = Some(open.zone);
    Ok(())
}

fn close_damaged_lines(
    person: &Person,
    shop: &mut Workshop,
    settled: &mut Settled,
) -> Result<(), String> {
    let damaged = shop.damaged_lines()?;
    if damaged == 0 {
        return Ok(());
    }
    person.tell(&format!(
        "{damaged} damaged in the journal: a line cannot be read, as after a power cut while it was \
         written. If it was about a change, that change is no longer known. Compare the unit with a \
         snapshot afterwards: argamak restore"
    ));
    shop.dismiss_damaged(&ask(person, DISMISS_PHRASE)?)?;
    let note = format!("lines of the journal closed because they cannot be read: {damaged}");
    settled.notes.push(note);
    Ok(())
}

fn ask(person: &Person, phrase: &str) -> Result<String, String> {
    person
        .ask(phrase)
        .ok_or_else(|| "nothing was typed, so nothing was settled".into())
}
