use std::borrow::{Borrow, Cow};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use once_cell::sync::Lazy;
use path_macro::path;
use regex::Regex;
use rustypipe::param::Language;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::model::DictEntry;

/// Get the path of the `testfiles` directory
pub static TESTFILES_DIR: Lazy<PathBuf> = Lazy::new(|| {
    path!(env!("CARGO_MANIFEST_DIR") / ".." / "testfiles")
        .canonicalize()
        .expect("codegen runs from a source checkout, which has a testfiles directory")
});
/// Get the path of the `dict` directory
pub static DICT_DIR: Lazy<PathBuf> = Lazy::new(|| path!(*TESTFILES_DIR / "dict"));
/// Get the path of the `src` directory
pub static SRC_DIR: Lazy<PathBuf> = Lazy::new(|| path!(env!("CARGO_MANIFEST_DIR") / ".." / "src"));

pub type Dictionary = BTreeMap<Language, DictEntry>;
type DictionaryOverride = BTreeMap<Language, DictOverrideEntry>;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct DictOverrideEntry {
    number_tokens: BTreeMap<String, Option<u8>>,
    number_nd_tokens: BTreeMap<String, Option<u8>>,
}

/// Read a JSON file
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let file = File::open(path).with_context(|| format!("could not open {}", path.display()))?;
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("could not parse {}", path.display()))
}

/// Write a value to a pretty-printed JSON file, replacing its content.
///
/// If the value cannot be serialized, the file stays as it was.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_string_pretty(value)
        .with_context(|| format!("could not serialize {}", path.display()))?;
    fs::write(path, json).with_context(|| format!("could not write {}", path.display()))
}

/// Write a value to a pretty-printed JSON file like [`write_json`], without the IP address
/// that YouTube puts into the stream URLs
pub fn write_testfile<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_string_pretty(value)
        .with_context(|| format!("could not serialize {}", path.display()))?;
    fs::write(path, redact_ip(&json).as_bytes())
        .with_context(|| format!("could not write {}", path.display()))
}

/// Replace the IP addresses in the `ip` parameters of all URLs, including URLs that are
/// themselves percent-encoded in a parameter or part of a nested JSON text
fn redact_ip(text: &str) -> Cow<'_, str> {
    static IP_PARAM: Lazy<Regex> = Lazy::new(|| {
        Regex::new(concat!(
            r"(?i)((?:[?&/]|(?:\\|%(?:25)*5C)u0026|%(?:25)*(?:3F|26|2F))ip(?:[=/]|%(?:25)*(?:3D|2F)))",
            r"(?:[0-9a-f.:]|%(?:25)*3A)+",
        ))
        .expect("valid regex literal")
    });
    IP_PARAM.replace_all(text, "${1}0.0.0.0")
}

/// Get an entry of the collected samples, with an error naming the key if it is missing
pub fn get_sample<'a, K, Q, V>(samples: &'a BTreeMap<K, V>, key: &Q) -> Result<&'a V>
where
    K: Borrow<Q> + Ord,
    Q: Ord + Debug + ?Sized,
{
    samples
        .get(key)
        .with_context(|| format!("no sample collected for {key:?}"))
}

/// Read `dictionary.json`
pub fn read_dict() -> Result<Dictionary> {
    read_json(&path!(*DICT_DIR / "dictionary.json"))
}

fn read_dict_override() -> Result<DictionaryOverride> {
    read_json(&path!(*DICT_DIR / "dictionary_override.json"))
}

/// Apply the manual overrides to the dictionary and write it to `dictionary.json`
pub fn write_dict(mut dict: Dictionary) -> Result<()> {
    fn apply_map<K: Clone + Ord, V: Clone>(map: &mut BTreeMap<K, V>, or: &BTreeMap<K, Option<V>>) {
        for (key, val) in or {
            match val {
                Some(val) => {
                    map.insert(key.clone(), val.clone());
                }
                None => {
                    map.remove(key);
                }
            }
        }
    }

    let dict_override = read_dict_override()?;
    for (lang, entry) in &mut dict {
        if let Some(or) = dict_override.get(lang) {
            apply_map(&mut entry.number_tokens, &or.number_tokens);
            apply_map(&mut entry.number_nd_tokens, &or.number_nd_tokens);
        }
    }

    write_json(&path!(*DICT_DIR / "dictionary.json"), &dict)
}

/// Reduce a date text to its lowercase words, without digits and punctuation
pub fn filter_datestr(string: &str) -> String {
    string
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if matches!(c, '\u{200b}' | '.' | ',') || c.is_ascii_digit() {
                None
            } else if c == '-' {
                Some(' ')
            } else {
                Some(c)
            }
        })
        .collect()
}

/// Reduce a number text to its lowercase words, without digits, separators and
/// text direction marks
pub fn filter_largenumstr(string: &str) -> String {
    string
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{200b}'
                    | '\u{202b}'
                    | '\u{202c}'
                    | '\u{202e}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '.'
                    | ','
            ) && !c.is_ascii_digit()
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Parse a string after removing all non-numeric characters
pub fn parse_numeric<F>(string: &str) -> std::result::Result<F, F::Err>
where
    F: FromStr,
{
    let mut buf = String::new();
    for c in string.chars() {
        if c.is_ascii_digit() {
            buf.push(c);
        }
    }
    buf.parse()
}

/// Parse all numbers occurring in a string and return them as a vec
pub fn parse_numeric_vec<F>(string: &str) -> Vec<F>
where
    F: FromStr,
{
    let mut numbers = vec![];

    let mut buf = String::new();
    for c in string.chars() {
        if c.is_ascii_digit() {
            buf.push(c);
        } else if !buf.is_empty() {
            if let Ok(n) = buf.parse::<F>() {
                numbers.push(n);
            }
            buf.clear();
        }
    }
    if !buf.is_empty() {
        if let Ok(n) = buf.parse::<F>() {
            numbers.push(n);
        }
    }

    numbers
}

/// Parse an English approximated number (e.g. `1.5M subscribers`)
pub fn parse_largenum_en(string: &str) -> Option<u64> {
    let (num, mut exp, filtered) = {
        let mut buf = String::new();
        let mut filtered = String::new();
        let mut exp = 0;
        let mut after_point = false;
        for c in string.chars() {
            if c.is_ascii_digit() {
                buf.push(c);

                if after_point {
                    exp -= 1;
                }
            } else if c == '.' {
                after_point = true;
            } else if !matches!(c, '\u{200b}' | '.' | ',') {
                filtered.push(c);
            }
        }
        (buf.parse::<u64>().ok()?, exp, filtered)
    };

    let lookup_token = |token: &str| match token {
        "K" => Some(3),
        "M" => Some(6),
        "B" => Some(9),
        _ => None,
    };

    exp += filtered
        .split_whitespace()
        .filter_map(lookup_token)
        .sum::<i32>();

    num.checked_mul((10_u64).checked_pow(exp.try_into().ok()?)?)
}

/// Parse textual video length (e.g. `0:49`, `2:02` or `1:48:18`)
/// and return the duration in seconds.
pub fn parse_video_length(text: &str) -> Option<u32> {
    static VIDEO_LENGTH_REGEX: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?:(\d+)[:.])?(\d{1,2})[:.](\d{2})").expect("valid regex literal")
    });
    let captures = VIDEO_LENGTH_REGEX.captures(text)?;
    let hours = match captures.get(1) {
        Some(hours) => hours.as_str().parse::<u32>().ok()?,
        None => 0,
    };
    // At most two digits each
    let minutes = captures[2].parse::<u32>().ok()?;
    let seconds = captures[3].parse::<u32>().ok()?;

    hours.checked_mul(3600)?.checked_add(minutes * 60 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_length() {
        assert_eq!(parse_video_length("0:49"), Some(49));
        assert_eq!(parse_video_length("2:02"), Some(122));
        assert_eq!(parse_video_length("1:48:18"), Some(6498));
        assert_eq!(parse_video_length("no length"), None);
    }

    #[test]
    fn value_that_is_no_json_keeps_the_file() {
        let path =
            std::env::temp_dir().join(format!("rustypipe-codegen-{}.json", std::process::id()));
        write_json(&path, &["old"]).unwrap();
        // JSON has no lists as keys
        let res = write_json(&path, &BTreeMap::from([([1, 2], "new")]));
        let content = read_json::<Vec<String>>(&path);
        fs::remove_file(&path).unwrap();

        assert!(res.is_err(), "a list became a key");
        assert_eq!(content.unwrap(), ["old"]);
    }

    #[test]
    fn testfiles_have_no_ip() {
        for (text, expected) in [
            (
                "https://a.test/videoplayback?expire=1&ip=192.0.2.1&id=o",
                "https://a.test/videoplayback?expire=1&ip=0.0.0.0&id=o",
            ),
            ("?ip=2001%3Adb8%3A%3A1&id=o", "?ip=0.0.0.0&id=o"),
            (
                "s=x&url=https%3A%2F%2Fa.test%2F%3Fa%3D1%26ip%3D2001%253Adb8%253A%253A1%26id%3Do",
                "s=x&url=https%3A%2F%2Fa.test%2F%3Fa%3D1%26ip%3D0.0.0.0%26id%3Do",
            ),
            (
                r"a=1\u0026ip=192.0.2.1\u0026b=2",
                r"a=1\u0026ip=0.0.0.0\u0026b=2",
            ),
            (
                "a%3D1%5Cu0026ip%3D192.0.2.1%5Cu0026id%3Do",
                "a%3D1%5Cu0026ip%3D0.0.0.0%5Cu0026id%3Do",
            ),
            ("/expire/1/ip/192.0.2.1/id/o", "/expire/1/ip/0.0.0.0/id/o"),
            ("?vip=1&ipbits=0&zip=2", "?vip=1&ipbits=0&zip=2"),
        ] {
            assert_eq!(redact_ip(text), expected);
        }
    }

    #[test]
    fn video_length_out_of_range() {
        // More seconds than a u32 can hold
        assert_eq!(parse_video_length("4000000000:00:00"), None);
        // More hours than a u32 can hold
        assert_eq!(parse_video_length("99999999999:00:01"), None);
        // Digits that are not ASCII
        assert_eq!(parse_video_length("१:२३"), None);
    }
}
