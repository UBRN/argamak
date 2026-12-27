//! One value inside a zone, and how its bytes are read. Where that would be a guess, the answer is a
//! reason and no value.

use crate::common::clean;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The keys of a field that are understood or that only concern display and
/// editing. Any other key may change what the bytes mean.
const FIELD_KEYS: [&str; 27] = [
    "_comment",
    "alt_name",
    "available_logic",
    "byte",
    "byte_range",
    "cfg_name_p",
    "cfg_tooltip",
    "comment",
    "decimals",
    "extra_name",
    "form_type",
    "id",
    "mask",
    "max",
    "min",
    "name",
    "name_original",
    "offset",
    "padding_byte",
    "params",
    "params_ref",
    "read_only",
    "scale",
    "signed",
    "tab",
    "type",
    "zoneLength",
];

/// One value inside a zone.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Field {
    pub name: String,
    pub extra_name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    form_type: Option<String>,
    byte: Option<usize>,
    mask: Option<String>,
    params: Option<Vec<Choice>>,
    params_ref: Option<String>,
    /// The list that `params_ref` names.
    #[serde(skip)]
    shared: Option<Arc<[Choice]>>,
    available_logic: Option<String>,
    #[serde(rename = "zoneLength")]
    zone_length: Option<Lengths>,
    byte_range: Option<usize>,
    padding_byte: Option<String>,
    scale: Option<f64>,
    offset: Option<f64>,
    decimals: Option<usize>,
    signed: bool,
    /// Why the definition as a whole cannot be used.
    #[serde(skip)]
    problem: Option<String>,
}

/// The zone length a field was written for; some files list several.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Lengths {
    One(usize),
    Any(Vec<usize>),
}

impl Lengths {
    fn include(&self, length: usize) -> bool {
        match self {
            Lengths::One(one) => *one == length,
            Lengths::Any(any) => any.contains(&length),
        }
    }
}

/// One value of a list, and what it means.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Choice {
    name: String,
    value: Option<String>,
    mask: Option<String>,
}

/// The longest known list has 177 choices.
const MAX_CHOICES: usize = 1000;

/// The lists of choices that several fields use, by name. A field holds a list and not a copy: a
/// file can name one list thousands of times. `None` stands for a list that is not understood.
pub type SharedChoices = BTreeMap<String, Option<Arc<[Choice]>>>;

pub fn read_shared(lists: &BTreeMap<String, Value>) -> SharedChoices {
    let read = |list| Vec::<Choice>::deserialize(list).ok().map(Arc::from);
    let lists = lists.iter();
    lists
        .map(|(name, list)| (name.clone(), read(list)))
        .collect()
}

fn mask_value(mask: &str) -> Option<u128> {
    u128::from_str_radix(mask, 2).ok()
}

/// The bytes as one number; at most 16 of them.
fn number(bytes: &[u8]) -> u128 {
    bytes.iter().fold(0, |all, b| all << 8 | u128::from(*b))
}

const TOO_SHORT: &str = "the zone data is too short for this field";

impl Field {
    /// Reads one field of a definition. One that is not understood stays in the list and decodes to
    /// nothing. `shared` holds the lists of choices that several fields use.
    pub fn read(entry: &Value, name: &str, shared: &SharedChoices) -> Field {
        let mut field = Field::deserialize(entry).unwrap_or_else(|_| Field {
            problem: Some("the definition is not understood".into()),
            ..Field::default()
        });
        let keys = entry.as_object().into_iter().flatten();
        if let Some((key, _)) = keys
            .into_iter()
            .find(|(key, _)| !FIELD_KEYS.contains(&key.as_str()))
        {
            field.problem = Some(format!("unknown key \"{}\" in the definition", clean(key)));
        }
        if field.params.is_none()
            && let Some(wanted) = &field.params_ref
        {
            field.shared = shared.get(wanted).cloned().flatten();
            if field.shared.is_none() {
                field.problem = Some("the shared list of choices is missing".into());
            }
        }
        if field.choices().len() > MAX_CHOICES {
            field.problem = Some("the list of choices is too long".into());
        }
        field.name = clean(name);
        field
    }

    fn choices(&self) -> &[Choice] {
        let own = self.params.as_deref();
        own.or(self.shared.as_deref()).unwrap_or_default()
    }

    pub fn value(&self, data: &[u8]) -> Result<Value, String> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        // A field written for one layout means nothing in another.
        if self
            .zone_length
            .as_ref()
            .is_some_and(|l| !l.include(data.len()))
        {
            return Err("the definition is for a zone of another length".into());
        }
        let numeric =
            self.scale.is_some() || self.offset.is_some() || self.decimals.is_some() || self.signed;
        let ranged = self.byte_range.is_some() || self.padding_byte.is_some();
        let kind = self.kind.as_deref();
        match self.form_type.as_deref().unwrap_or_default() {
            "checkbox" | "combobox" if numeric || ranged => {
                Err("a choice cannot be scaled, signed or ranged".into())
            }
            "checkbox" if matches!(kind, None | Some("bool" | "raw")) => self.checkbox(data),
            "combobox" if matches!(kind, None | Some("bool" | "hex" | "raw")) => {
                self.combobox(data)
            }
            "string" => match (&self.mask, self.byte_range) {
                (Some(_), None) if !ranged => self.masked_number(data),
                (None, Some(length)) if !numeric => self.range(data, length),
                (None, None) if !numeric && !ranged => self.whole(data),
                _ => Err("this combination of keys is not understood".into()),
            },
            _ => Err("this kind of field is not understood".into()),
        }
    }

    /// The data from the field's first byte on.
    fn rest<'a>(&self, data: &'a [u8]) -> Result<&'a [u8], String> {
        let rest = data.get(self.byte.unwrap_or(0)..);
        rest.filter(|rest| !rest.is_empty())
            .ok_or_else(|| TOO_SHORT.into())
    }

    /// The mask, and the bytes it covers. As in the original application the
    /// number of bytes follows from the highest bit of the mask.
    fn masked<'a>(&self, data: &'a [u8]) -> Result<(u128, &'a [u8]), String> {
        let mask = self.mask.as_deref().and_then(mask_value);
        let mask = mask.filter(|mask| *mask != 0);
        let mask = mask.ok_or("the mask is not understood")?;
        let width = u128::BITS.saturating_sub(mask.leading_zeros()).div_ceil(8) as usize;
        let bytes = self.rest(data)?.get(..width);
        Ok((mask, bytes.ok_or(TOO_SHORT)?))
    }

    fn checkbox(&self, data: &[u8]) -> Result<Value, String> {
        let active_low = match self.available_logic.as_deref() {
            Some("active_low") => true,
            Some("active_high") => false,
            None if self.mask.is_none() => false,
            // The original application reads a mask without it as active low.
            // Nothing says that this is meant, so it is not guessed.
            _ => return Err("the active level is not defined".into()),
        };
        let set = if self.mask.is_some() {
            let (mask, bytes) = self.masked(data)?;
            if mask.count_ones() != 1 || bytes.len() != 1 {
                return Err("a checkbox mask must select one bit of one byte".into());
            }
            number(bytes) & mask != 0
        } else {
            // Without a mask the whole zone is one 00 or 01 byte.
            match (self.byte.unwrap_or(0), data) {
                (0, [0]) => false,
                (0, [1]) => true,
                _ => return Err("the zone is not a single 00 or 01 byte".into()),
            }
        };
        Ok(Value::from(set != active_low))
    }

    fn combobox(&self, data: &[u8]) -> Result<Value, String> {
        if self.mask.is_none() {
            return Err("a choice without a mask is not understood".into());
        }
        let (mask, bytes) = self.masked(data)?;
        // Compared where it stands, not shifted, as in the original.
        let current = number(bytes) & mask;
        let choices: Vec<(u128, &str)> = self
            .choices()
            .iter()
            .filter_map(|choice| {
                let wanted = match (&choice.value, &choice.mask) {
                    (Some(value), None) => u128::from_str_radix(value, 16).ok(),
                    (None, Some(bits)) => mask_value(bits),
                    _ => None,
                };
                wanted.map(|wanted| (wanted, choice.name.as_str()))
            })
            .collect();
        // Some lists count from the field's lowest bit although they are
        // compared in place: a value would then be read as another one.
        let shift = mask.trailing_zeros();
        if shift > 0
            && current != 0
            && choices.iter().all(|(wanted, _)| *wanted <= mask >> shift)
            && choices.iter().any(|(wanted, _)| *wanted & !mask != 0)
        {
            return Err("the choices seem to be numbered from the field's lowest bit".into());
        }
        let mut found: Vec<&str> = Vec::new();
        for &(wanted, name) in &choices {
            if wanted == current && !found.contains(&name) {
                found.push(name);
            }
        }
        match found[..] {
            [name] => Ok(Value::from(clean(name))),
            [] => Err(format!("value 0x{current:X} matches no choice")),
            _ => Err(format!("value 0x{current:X} matches several choices")),
        }
    }

    /// A number cut out by a mask: shifted down, then signed, scaled or, for a
    /// mileage, divided by ten.
    fn masked_number(&self, data: &[u8]) -> Result<Value, String> {
        let kind = self.kind.as_deref();
        if !matches!(
            kind,
            None | Some("raw" | "hex" | "int" | "string" | "mileage")
        ) {
            return Err("this kind of number is not understood".into());
        }
        let (mask, bytes) = self.masked(data)?;
        let code = (number(bytes) & mask) >> mask.trailing_zeros();
        let too_long = |_| "the number is too long";
        let mut code = i64::try_from(code).map_err(too_long)?;
        if self.signed {
            let field = mask >> mask.trailing_zeros();
            let bits = field.count_ones();
            if field & field.wrapping_add(1) != 0 || bits > 32 {
                return Err("a signed number needs up to 32 bits side by side".into());
            }
            // The values from half of the range on stand for the negative ones.
            let range = 1_i64.checked_shl(bits).unwrap_or(i64::MAX);
            if code >= range / 2 {
                code = code.saturating_sub(range);
            }
        }
        let mileage = kind == Some("mileage");
        match self.scale {
            Some(scale) => {
                if scale == 0.0 || mileage || self.decimals.is_some_and(|d| d > 10) {
                    return Err("the scale cannot be applied".into());
                }
                let value = self.offset.unwrap_or(0.0) + code as f64 * scale;
                let value = match self.decimals {
                    Some(places) => format!("{value:.places$}").parse().unwrap_or(value),
                    None => value,
                };
                match value.is_finite() {
                    true => Ok(Value::from(value)),
                    false => Err("the scaled value is too large".into()),
                }
            }
            None if self.offset.is_some() || self.decimals.is_some() => {
                Err("an offset or decimals without a scale".into())
            }
            None if mileage => Ok(Value::from(code as f64 / 10.0)),
            None => Ok(Value::from(code)),
        }
    }

    /// A slice of the zone: hex, text or a date.
    fn range(&self, data: &[u8], length: usize) -> Result<Value, String> {
        let bytes = self.rest(data)?.get(..length);
        let bytes = bytes.filter(|b| !b.is_empty()).ok_or(TOO_SHORT)?;
        let hex = || -> String { bytes.iter().map(|b| format!("{b:02X}")).collect() };
        match self.kind.as_deref() {
            // Supplier, system and tool codes are shown as they are: the
            // tables that name them stay with the definitions.
            None | Some("raw" | "zi_sup" | "zi_sys" | "zi_tool") => Ok(Value::from(hex())),
            Some("zi_cal") => Ok(Value::from(format!("96{}80", hex()))),
            Some("string_ascii") => {
                let padding = match &self.padding_byte {
                    Some(text) => Some(
                        u8::from_str_radix(text, 16)
                            .map_err(|_| "the padding is not understood")?,
                    ),
                    None => None,
                };
                ascii(bytes, padding)
            }
            Some("string_date") => date(bytes),
            Some(_) => Err("this kind of byte range is not understood".into()),
        }
    }

    /// A field without mask or byte range is the zone from its first byte on.
    fn whole(&self, data: &[u8]) -> Result<Value, String> {
        if self.byte.unwrap_or(0) != 0 {
            return Err("the definition does not say how long the field is".into());
        }
        let bytes = self.rest(data)?;
        let short = || match bytes.len() <= 4 {
            true => Ok(number(bytes) as u64),
            false => Err("the number is too long".to_owned()),
        };
        match self.kind.as_deref() {
            Some("string_ascii") => ascii(bytes, None),
            Some("string_date") => date(bytes),
            Some("int") => short().map(Value::from),
            Some("mileage") => short().map(|n| Value::from(n as f64 / 10.0)),
            _ => Err("raw data".into()),
        }
    }

    /// Whether it holds text that somebody wrote, such as a name or a number plate.
    pub fn is_text(&self) -> bool {
        self.kind.as_deref() == Some("string_ascii")
    }

    pub fn is_choice(&self) -> bool {
        matches!(self.form_type.as_deref(), Some("checkbox" | "combobox"))
    }
}

fn ascii(bytes: &[u8], padding: Option<u8>) -> Result<Value, String> {
    let end = bytes
        .iter()
        .rposition(|b| !matches!(b, 0x00 | 0xFF | b' ') && Some(*b) != padding)
        .map_or(0, |last| last.saturating_add(1));
    let text = bytes.get(..end).unwrap_or_default();
    if text.is_empty() {
        return Err("the text is empty".into());
    }
    if !text.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return Err("not printable text".into());
    }
    Ok(Value::from(String::from_utf8_lossy(text).into_owned()))
}

/// Three bytes, day month year, as "DD.MM.YY". Units store them as numbers or
/// as decimal digits; when both give a date and the dates differ, neither is
/// shown. (The original application takes the numbers.)
fn date(bytes: &[u8]) -> Result<Value, String> {
    let [day, month, year] = bytes else {
        return Err("a date has three bytes".into());
    };
    let valid = |day: u8, month: u8| (1..=31).contains(&day) && (1..=12).contains(&month);
    let numbers =
        (valid(*day, *month) && *year < 30).then(|| format!("{day:02}.{month:02}.{year:02}"));
    let decimal = |b: u8| {
        let (tens, ones) = (b >> 4, b & 0x0F);
        (tens <= 9 && ones <= 9).then_some(tens.saturating_mul(10).saturating_add(ones))
    };
    let digits = match (decimal(*day), decimal(*month), decimal(*year)) {
        (Some(d), Some(m), Some(_)) if valid(d, m) => {
            Some(format!("{day:02X}.{month:02X}.{year:02X}"))
        }
        _ => None,
    };
    match (numbers, digits) {
        (Some(a), Some(b)) if a != b => Err("the date can be read two ways".into()),
        (Some(date), _) | (None, Some(date)) => Ok(Value::from(date)),
        (None, None) => Err("not a date".into()),
    }
}
