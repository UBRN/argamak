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
        let snapshots = workshop(start)?.snapshots()?;
        let list = Snapshots { source, snapshots };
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
    if let Some(open) = shop.open_change()? {
        person.tell(&change_text::open_change(&open));
        settled.zone = Some(open.zone.clone());
        let typed = ask(&person, &recovery_phrase(open.zone_id, &accepted))?;
        match shop.recover(&accepted, &typed) {
            Ok(done) => {
                (settled.state, settled.text) = (done.state, done.text);
                settled.notes = done.notes;
            }
            Err(reason) if shop.is_unprovable()? => {
                person.tell(&reason);
                shop.close_unknown(&ask(&person, &closing_phrase(open.zone_id))?)?;
                settled.state = "closed without proof";
                settled.text = "the change was closed without knowing what the unit holds".into();
            }
            Err(reason) => return Err(reason),
        }
    }
    let damaged = shop.damaged_lines()?;
    if damaged > 0 {
        person.tell(&format!(
            "{damaged} lines of the journal cannot be read, as after a power cut while one was \
             written. If one of them was about a change, that change is no longer known. Compare \
             the unit with a snapshot afterwards: argamak restore"
        ));
        shop.dismiss_damaged(&ask(&person, DISMISS_PHRASE)?)?;
        settled.notes.push(format!(
            "{damaged} damaged lines of the journal were closed"
        ));
    }
    print(json, &settled, change_text::settled)
}

fn ask(person: &Person, phrase: &str) -> Result<String, String> {
    person
        .ask(phrase)
        .ok_or_else(|| "nothing was typed, so nothing was settled".into())
}
