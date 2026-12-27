//! What may be shown of a value of a report. The file can hold anything, also a number that says
//! whose car or unit this is, and a result gets passed around. So each value has the one form it is
//! expected to have, and nothing else of the file is shown: what is allowed is listed, not what is not.

/// The processors that `uname -m` names on Linux.
const PROCESSORS: [&str; 27] = [
    "armv7l",
    "armv7b",
    "armv5tel",
    "armv5tejl",
    "armv6l",
    "armv8l",
    "armv8b",
    "aarch64",
    "arm64",
    "x86_64",
    "i386",
    "i486",
    "i586",
    "i686",
    "ppc",
    "ppc64",
    "ppc64le",
    "mips",
    "mips64",
    "riscv32",
    "riscv64",
    "s390x",
    "sh4",
    "sparc64",
    "m68k",
    "ia64",
    "loongarch64",
];

/// The processor features that a head unit needs one of.
const WANTED: [&str; 3] = ["vfpv3", "vfpv3d16", "vfpv4"];

/// The longest name of a head unit after "HU_".
const UNIT_LENGTH: usize = 20;

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Two to four short numbers with dots, such as "3.12.25". The first has at most two digits.
fn dotted(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    let first_is_short = parts.first().is_some_and(|first| first.len() <= 2);
    let short = |part: &&str| digits(part) && part.len() <= 3;
    (2..=4).contains(&parts.len()) && first_is_short && parts.iter().all(short)
}

/// The first two numbers of a version such as "3.12.25-rt". The value has to begin with them and be
/// one word: "+3.2" or two versions in one value say nothing that is certain.
pub(super) fn version(text: &str) -> Option<(u32, u32)> {
    let (major, rest) = text.split_once('.')?;
    let minor = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    if !digits(major) || !digits(minor) || text.split_whitespace().count() != 1 {
        return None;
    }
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The name of a processor that is known.
pub(super) fn processor(text: &str) -> Option<String> {
    PROCESSORS.contains(&text).then(|| text.to_owned())
}

/// Whether a list of processor features has a wanted one; `None` when it is no such list, which is
/// taken to be at least two words in lower case.
pub(super) fn has_wanted_feature(list: &str) -> Option<bool> {
    let words: Vec<&str> = list.split_whitespace().collect();
    if words.iter().any(|word| WANTED.contains(word)) {
        return Some(true);
    }
    let plain = |word: &&str| {
        word.starts_with(|c: char| c.is_ascii_lowercase())
            && word
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    (words.len() >= 2 && words.iter().all(plain)).then_some(false)
}

/// The wanted features that are in a list, and nothing else of it.
pub(super) fn features(list: &str) -> Option<String> {
    has_wanted_feature(list)?;
    let found: Vec<&str> = list
        .split_whitespace()
        .filter(|word| WANTED.contains(word))
        .collect();
    Some(found.join(" "))
}

/// The numbers and dots with which a kernel version begins; what a maker adds is left out.
pub(super) fn kernel(text: &str) -> Option<String> {
    version(text)?;
    let numbers = text
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()?;
    let numbers = numbers.trim_end_matches('.');
    dotted(numbers).then(|| numbers.to_owned())
}

pub(super) fn library(text: &str) -> Option<String> {
    dotted(text).then(|| text.to_owned())
}

/// The software version of this head unit: a date and time as 12 digits, year first.
pub(super) fn software(text: &str) -> Option<String> {
    if text.len() != 12 || !digits(text) {
        return None;
    }
    let number = |from, to| text.get(from..to)?.parse::<u32>().ok();
    let (year, month, day) = (number(0, 4)?, number(4, 6)?, number(6, 8)?);
    let (hour, minute) = (number(8, 10)?, number(10, 12)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    let real = (2000..=2099).contains(&year) && (1..=days).contains(&day);
    (real && hour < 24 && minute < 60).then(|| text.to_owned())
}

pub(super) fn root_mode(text: &str) -> Option<String> {
    ["ro", "rw"].contains(&text).then(|| text.to_owned())
}

/// An amount of space: a plain number.
pub(super) fn amount(text: &str) -> Option<String> {
    (digits(text) && text.len() <= 10).then(|| text.to_owned())
}

/// The name of a head unit: the wanted one, however it is typed, or one of the same kind.
pub(super) fn unit(text: &str, wanted: &str) -> Option<String> {
    if text.eq_ignore_ascii_case(wanted) {
        return Some(wanted.to_owned());
    }
    let rest = text.strip_prefix("HU_")?;
    let plain = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    let fits = (1..=UNIT_LENGTH).contains(&rest.len()) && rest.bytes().all(plain);
    fits.then(|| text.to_owned())
}
