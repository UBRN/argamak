//! What may be changed in one kind of unit, put together from what is known about it, and which
//! zones are watched while that happens.

use super::setting;
use super::{Change, Kind, Mark, Rules};
use crate::common::{ZoneId, clean};
use crate::knowledge::definitions::ZoneFile;
use crate::knowledge::{
    Field, Module, Never, Profile, SERIAL_NUMBER, VARIANT_IDENTIFIER, Variant, never_changed,
};
use std::collections::BTreeSet;

/// For [`Rules::encode`].
pub(super) fn encode(field: &Field, old: &[u8], choice: &str) -> Result<Vec<u8>, String> {
    setting::encode(field, old, choice).map_err(|reason| reason.to_string())
}

/// For [`Rules::decode`].
pub(super) fn decode(field: &Field, bytes: &[u8]) -> Result<String, String> {
    match setting::decode(field, bytes) {
        Ok(choice) => Ok(choice.name.clone()),
        Err(reason) => Err(reason.to_string()),
    }
}

impl Rules {
    pub(super) fn of(
        profile: &Profile,
        module: &Module,
        variant: &Variant,
    ) -> Result<Rules, String> {
        let never = never_changed()?.into_iter();
        let never = never.filter(|never| never.is_for(&profile.id, &module.name));
        let marks = variant.marks().into_iter().map(|mark| Mark {
            answer: VARIANT_IDENTIFIER,
            first: mark.first,
            any_of: mark.any_of.to_vec(),
        });
        Ok(Rules {
            kind: Kind {
                profile: profile.id.clone(),
                module: module.name.clone(),
                variant: variant.name.clone(),
                marks: marks.collect(),
                serial: SERIAL_NUMBER,
            },
            fields: variant.settings.iter().map(|s| s.field()).collect(),
            writable: variant.settings.iter().map(|s| s.zone).collect(),
            denied: never.flat_map(|never: Never| never.zones()).collect(),
            identity: module.identity.iter().copied().collect(),
            volatile: module.live.iter().copied().collect(),
            encode,
            decode,
        })
    }

    /// Says what there is to choose from, where a person or an assistant took a wrong name. Whether the
    /// zone may be changed at all is judged by the plan.
    pub(super) fn known_names(&self, change: &Change) -> Result<(), String> {
        let fields: Vec<&Field> = self
            .fields
            .iter()
            .filter(|f| f.zone == change.zone)
            .collect();
        let Some(field) = fields.iter().find(|field| field.name == change.field) else {
            let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
            return match names.is_empty() {
                true => Ok(()),
                false => Err(format!(
                    "zone {:04X} has no setting named \"{}\"; it has: {}",
                    change.zone,
                    clean(&change.field),
                    names.join(", ")
                )),
            };
        };
        let choices: Vec<&str> = field
            .choices
            .iter()
            .map(|choice| choice.name.as_str())
            .collect();
        match choices.contains(&change.choice.as_str()) {
            true => Ok(()),
            false => Err(format!(
                "{} cannot be \"{}\"; choose from: {}",
                field.name,
                clean(&change.choice),
                choices.join(", ")
            )),
        }
    }

    /// Every zone that is known of this unit, also those that are never changed: they are read
    /// before and after, to see that nothing happened to them.
    pub(super) fn known_zones(&self, definitions: Option<&ZoneFile>) -> Vec<ZoneId> {
        let defined = definitions.into_iter().flat_map(|file| file.zones.keys());
        let lists = [&self.writable, &self.denied, &self.identity, &self.volatile];
        let all: BTreeSet<ZoneId> = lists
            .into_iter()
            .flatten()
            .chain(defined)
            .copied()
            .collect();
        all.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::car::LONGEST_ZONE;
    use crate::knowledge::{self, Choice};

    /// A zone that holds these bits of `field`, with every other bit set.
    fn zone_with(field: &Field, bits: u64) -> Vec<u8> {
        let value = (bits | !field.mask).to_be_bytes();
        let mut zone = vec![0xFF; field.zone_length];
        zone[field.first..field.first + field.width].copy_from_slice(&value[8 - field.width..]);
        zone
    }

    /// Sets a zone to each choice and back.
    fn try_every_choice(field: &Field) {
        assert!(field.zone_length <= LONGEST_ZONE);
        for from in &field.choices {
            let old = zone_with(field, from.bits);
            for to in field.choices.iter().filter(|to| *to != from) {
                let new = encode(field, &old, &to.name).unwrap();
                assert_eq!(decode(field, &new).as_ref(), Ok(&to.name));
                assert_eq!(encode(field, &new, &from.name), Ok(old.clone()));
            }
        }
    }

    #[test]
    fn every_known_setting_can_be_changed_and_changed_back() {
        let mut settings = 0;
        for profile in knowledge::all().unwrap() {
            for module in &profile.modules {
                for variant in &module.variants {
                    let rules = Rules::of(&profile, module, variant).unwrap();
                    assert!(
                        rules.writable.is_disjoint(&rules.denied),
                        "{}",
                        variant.name
                    );
                    settings += rules.fields.len();
                    rules.fields.iter().for_each(try_every_choice);
                }
            }
        }
        assert!(settings >= 11, "{settings}");
    }

    /// No known setting is like this yet, but a file may describe one.
    #[test]
    fn a_setting_across_two_bytes_of_a_longer_zone_is_no_different() {
        let choice = |name: &str, bits| Choice {
            name: name.into(),
            bits,
        };
        try_every_choice(&Field {
            zone: 0x2100,
            name: "invented".into(),
            zone_length: 4,
            first: 1,
            width: 2,
            mask: 0x0180,
            choices: vec![choice("off", 0), choice("low", 0x80), choice("high", 0x100)],
        });
    }
}
