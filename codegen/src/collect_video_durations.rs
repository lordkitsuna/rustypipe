use std::collections::BTreeMap;

use anyhow::{ensure, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use path_macro::path;
use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use rustypipe::param::{Language, LANGUAGES};

use crate::model::{Channel, QBrowse, TimeAgo, TimeUnit};
use crate::util::{self, DICT_DIR};

type CollectedDurations = BTreeMap<Language, BTreeMap<String, u32>>;

/// Collect the video duration texts in every supported language
/// and write them to `testfiles/dict/video_duration_samples.json`.
///
/// The length of YouTube short videos is only available in textual form.
/// To parse it correctly, we need to collect samples of this text in every
/// language. We collect these samples from regular channel videos because these
/// include a textual duration in addition to the easy to parse "mm:ss"
/// duration format.
pub async fn collect_video_durations(concurrency: usize) -> Result<()> {
    let json_path = path!(*DICT_DIR / "video_duration_samples.json");
    let rp = RustyPipe::new();

    let channels = [
        "UCq-Fj5jknLsUf-MWSy4_brA",
        "UCMcS5ITpSohfr8Ppzlo4vKw",
        "UCXuqSBlHAE6Xw-yeJA0Tunw",
    ];

    let durations: CollectedDurations = stream::iter(LANGUAGES)
        .map(|lang| {
            let rp = rp.query().lang(lang);
            async move {
                let mut map = BTreeMap::new();

                for (n, ch_id) in channels.iter().enumerate() {
                    get_channel_vlengths(&rp, ch_id, &mut map)
                        .await
                        .with_context(|| format!("{lang}-{n}"))?;
                    println!("collected {lang}-{n}");
                }

                // Since we are only parsing shorts durations, we do not need durations >= 1h
                let map = map.into_iter().filter(|(_, v)| v < &3600).collect();
                anyhow::Ok((lang, map))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect()
        .await?;

    util::write_json(&json_path, &durations)
}

/// Meaning of the words in the duration texts of a language.
///
/// The value is `None` if the samples contradict each other.
type DurationWords = BTreeMap<String, Option<TimeAgo>>;

/// Attempt to parse the texts collected by `collect-video-durations`
/// and write the time units found to `dictionary.json`.
pub fn parse_video_durations() -> Result<()> {
    let json_path = path!(*DICT_DIR / "video_duration_samples.json");
    let durations: CollectedDurations = util::read_json(&json_path)?;

    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let mut e_langs = dict_entry.equivalent.clone();
        e_langs.push(lang);

        for lang in e_langs {
            let mut words = DurationWords::new();
            for (txt, d) in util::get_sample(&durations, &lang)? {
                parse_duration_txt(&mut words, lang, dict_entry.by_char, txt, *d)
                    .with_context(|| format!("{lang}: could not parse `{txt}`"))?;
            }

            for (word, val) in words {
                if let Some(val) = val {
                    dict_entry.timeago_tokens.insert(word, val.to_string());
                }
            }
        }
    }

    util::write_dict(dict)
}

/// Add the words of a duration text to the map, using the known duration in seconds
/// to find out which words are minutes and which are seconds
fn parse_duration_txt(
    words: &mut DurationWords,
    lang: Language,
    by_char: bool,
    txt: &str,
    duration: u32,
) -> Result<()> {
    let (m, s) = split_duration(duration);

    let mut parts =
        split_duration_txt(txt, matches!(lang, Language::Si | Language::Sw)).into_iter();
    let first = parts.next().context("empty text")?;

    match parts.next() {
        Some(second) => {
            add_segment(words, by_char, &first, m, TimeUnit::Minute)?;
            add_segment(words, by_char, &second, s, TimeUnit::Second)?;
        }
        None if s == 0 => add_segment(words, by_char, &first, m, TimeUnit::Minute)?,
        None if m == 0 => add_segment(words, by_char, &first, s, TimeUnit::Second)?,
        None => {
            let separator = txt.find([',', 'و']).context("only 1 part")?;
            let (minutes_txt, seconds_txt) = txt.split_at(separator);
            let segment = |txt: &str| {
                split_duration_txt(txt, matches!(lang, Language::Si | Language::Sw))
                    .into_iter()
                    .next()
                    .context("empty part")
            };
            add_segment(words, by_char, &segment(minutes_txt)?, m, TimeUnit::Minute)?;
            add_segment(words, by_char, &segment(seconds_txt)?, s, TimeUnit::Second)?;
        }
    }

    ensure!(parts.next().is_none(), "more than 2 parts");
    Ok(())
}

/// Add the words of a text segment, which has to stand for the expected number of time units
fn add_segment(
    words: &mut DurationWords,
    by_char: bool,
    segment: &DurationTxtSegment,
    expected: u32,
    unit: TimeUnit,
) -> Result<()> {
    // Texts without a number stand for one unit, or for two if the language has a dual form
    let n = segment.digits.parse::<u32>().unwrap_or(1);
    ensure!(
        n == expected || n.checked_mul(2) == Some(expected),
        "expected {expected} ({unit:?}), found {n}"
    );
    let factor = expected.checked_div(n).context("duration of zero")?;
    let val = TimeAgo {
        n: u8::try_from(factor)?,
        unit,
    };

    if by_char {
        for c in segment.word.chars().filter(|c| !c.is_whitespace()) {
            add_word(words, &c.to_string(), val);
        }
    } else {
        for word in segment.word.split_whitespace() {
            add_word(words, word, val);
        }
    }
    Ok(())
}

fn add_word(words: &mut DurationWords, word: &str, val: TimeAgo) {
    if is_stop_word(word) {
        return;
    }
    let entry = words.entry(word.to_owned()).or_insert(Some(val));
    if *entry != Some(val) {
        *entry = None;
    }
}

/// Words that join the minutes and seconds, mostly "and"
fn is_stop_word(word: &str) -> bool {
    matches!(
        word,
        "na" | "y"
            | "و"
            | "ja"
            | "et"
            | "e"
            | "i"
            | "և"
            | "og"
            | "en"
            | "и"
            | "a"
            | "és"
            | "ir"
            | "un"
            | "și"
            | "in"
            | "และ"
            | "\u{0456}"
            | "鐘"
            | "eta"
            | "અને"
            | "और"
            | "കൂടാതെ"
            | "සහ"
    )
}

/// Split a duration in seconds into minutes and seconds
fn split_duration(d: u32) -> (u32, u32) {
    (d / 60, d % 60)
}

#[derive(Debug, Default)]
struct DurationTxtSegment {
    digits: String,
    word: String,
}

/// Split a duration text into segments with one number each.
///
/// `start_c`: the word comes before the number in this language
fn split_duration_txt(txt: &str, start_c: bool) -> Vec<DurationTxtSegment> {
    let mut segments = Vec::new();

    // 1: parse digits, 2: parse word
    let mut state: u8 = 0;
    let mut seg = DurationTxtSegment::default();

    for c in txt.chars() {
        if c.is_ascii_digit() {
            if state == 2 && (!seg.digits.is_empty() || (!start_c && segments.is_empty())) {
                segments.push(seg);
                seg = DurationTxtSegment::default();
            }
            seg.digits.push(c);
            state = 1;
        } else {
            if (state == 1) && (!seg.word.is_empty() || (start_c && segments.is_empty())) {
                segments.push(seg);
                seg = DurationTxtSegment::default();
            }
            if c != ',' {
                seg.word.extend(c.to_lowercase());
            }
            state = 2;
        }
    }
    if !seg.word.is_empty() || !seg.digits.is_empty() {
        segments.push(seg);
    }

    segments
}

async fn get_channel_vlengths(
    query: &RustyPipeQuery,
    channel_id: &str,
    map: &mut BTreeMap<String, u32>,
) -> Result<()> {
    let resp = query
        .raw(
            ClientType::Desktop,
            "browse",
            &QBrowse {
                browse_id: channel_id,
                params: Some("EgZ2aWRlb3MYASAAMAE"),
            },
        )
        .await?;

    let channel = serde_json::from_str::<Channel>(&resp)?;

    let tab = channel
        .contents
        .two_column_browse_results_renderer
        .tabs
        .into_iter()
        .next()
        .context("no video tab")?
        .tab_renderer
        .content
        .rich_grid_renderer;

    for c in tab.contents {
        let lt = c.rich_item_renderer.content.video_renderer.length_text;
        let duration = util::parse_video_length(&lt.simple_text)
            .with_context(|| format!("invalid video length `{}`", lt.simple_text))?;
        map.insert(lt.accessibility.accessibility_data.label, duration);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashSet;

    use intl_pluralrules::{PluralRuleType, PluralRules};
    use unic_langid::LanguageIdentifier;

    #[test]
    fn duration_words() {
        let mut words = DurationWords::new();
        let mut parse = |txt, d| parse_duration_txt(&mut words, Language::En, false, txt, d);

        parse("1 minute, 5 seconds", 65).unwrap();
        parse("2 minutes", 120).unwrap();
        assert!(parse("3 minutes", 120).is_err(), "text and value differ");
        assert!(parse("", 0).is_err(), "empty text");

        let minute = Some(TimeAgo {
            n: 1,
            unit: TimeUnit::Minute,
        });
        assert_eq!(words["minute"], minute);
        assert_eq!(words["minutes"], minute);
        assert_eq!(words["seconds"].map(|val| val.unit), Some(TimeUnit::Second));
    }

    /// Arabic has words for "one" and "two" of a unit, without a number
    #[test]
    fn minutes_without_a_number() {
        let mut words = DurationWords::new();
        parse_duration_txt(&mut words, Language::Ar, false, "دقيقتان، و5 ثوانٍ", 125).unwrap();
        assert_eq!(
            words["دقيقتان،"],
            Some(TimeAgo {
                n: 2,
                unit: TimeUnit::Minute
            })
        );
    }

    #[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
    enum PluralCategory {
        Zero,
        One,
        Two,
        Few,
        Many,
        Other,
    }

    impl From<intl_pluralrules::PluralCategory> for PluralCategory {
        fn from(value: intl_pluralrules::PluralCategory) -> Self {
            match value {
                intl_pluralrules::PluralCategory::ZERO => Self::Zero,
                intl_pluralrules::PluralCategory::ONE => Self::One,
                intl_pluralrules::PluralCategory::TWO => Self::Two,
                intl_pluralrules::PluralCategory::FEW => Self::Few,
                intl_pluralrules::PluralCategory::MANY => Self::Many,
                intl_pluralrules::PluralCategory::OTHER => Self::Other,
            }
        }
    }

    /// Verify that the duration sample set covers all pluralization variants of the languages
    #[test]
    fn check_video_duration_samples() {
        let json_path = path!(*DICT_DIR / "video_duration_samples.json");
        let durations: CollectedDurations = util::read_json(&json_path).unwrap();
        let mut failed = false;

        for (lang, durations) in durations {
            let ul: LanguageIdentifier =
                lang.to_string().split('-').next().unwrap().parse().unwrap();

            let pr = PluralRules::create(ul, PluralRuleType::CARDINAL)
                .unwrap_or_else(|_| panic!("{}", lang.to_string()));

            let mut plurals_m: HashSet<PluralCategory> = HashSet::new();
            for n in 1..60 {
                plurals_m.insert(pr.select(n).unwrap().into());
            }
            let mut plurals_s = plurals_m.clone();

            for v in durations.values() {
                let (m, s) = split_duration(*v);
                plurals_m.remove(&pr.select(m).unwrap().into());
                plurals_s.remove(&pr.select(s).unwrap().into());
            }

            if !plurals_m.is_empty() {
                println!("{lang}: missing minutes {plurals_m:?}");
                failed = true;
            }

            if !plurals_s.is_empty() {
                println!("{lang}: missing seconds {plurals_s:?}");
                failed = true;
            }
        }

        assert!(!failed, "samples miss plural forms, see the output above");
    }
}
