use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use path_macro::path;
use rustypipe::client::RustyPipe;
use rustypipe::param::{Language, LANGUAGES};
use serde::{Deserialize, Serialize};

use crate::util::{self, Dictionary, DICT_DIR};

type CollectedDates = BTreeMap<Language, BTreeMap<DateCase, String>>;

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
enum DateCase {
    Today,
    Yesterday,
    Ago,
    Jan,
    Feb,
    Mar,
    Apr,
    May,
    Jun,
    Jul,
    Aug,
    Sep,
    Oct,
    Nov,
    Dec,
}

/// Collect 'Playlist updated' dates in every supported language
/// and write them to `testfiles/dict/playlist_samples.json`.
///
/// YouTube's API outputs the update date of playlists only in a
/// textual format (e.g. *Last updated on Jan 3, 2020*), which varies
/// by language.
///
/// For recently updated playlists YouTube shows 'today', 'yesterday'
/// and 'x<=7 days ago' instead of the literal date.
///
/// To parse these dates correctly we need to collect a sample set
/// in every language.
///
/// This set includes
/// - one playlist updated today
/// - one playlist updated yesterday
/// - one playlist updated 2-7 days ago
/// - one playlist from every month. Note that there should not
///   be any dates which include the same number twice (e.g. 01.01.2020).
///
/// **IMPORTANT:**
///
/// Because the relative dates change with time, the first three playlists
/// have to checked and eventually changed before running the program.
pub async fn collect_dates(concurrency: usize) -> Result<()> {
    let json_path = path!(*DICT_DIR / "playlist_samples.json");

    // These are the sample playlists
    let cases = [
        (DateCase::Today, "PL3oW2tjiIxvQ98ZTLhBh5soCbE1mC3uAT"),
        (DateCase::Yesterday, "PLGBuKfnErZlCkRRgt06em8nbXvcV5Sae7"),
        (DateCase::Ago, "PLAQ7nLSEnhWTEihjeM1I-ToPDJEKfZHZu"),
        (DateCase::Jan, "PL1J-6JOckZtFjcni6Xj1pLYglJp6JCpKD"),
        (DateCase::Feb, "PL1J-6JOckZtETrbzwZE7mRIIK6BzWNLAs"),
        (DateCase::Mar, "PL1J-6JOckZtG3AVdvBXhMO64mB2k3BtKi"),
        (DateCase::Apr, "PL1J-6JOckZtE_rUpK24S6X5hOE4eQoprN"),
        (DateCase::May, "PL1J-6JOckZtG1ThBxoSLFL-Jg4sa2iX_a"),
        (DateCase::Jun, "PL1J-6JOckZtF_wSzkXBl91pit9d6Fh0QF"),
        (DateCase::Jul, "PL1J-6JOckZtE_P9Xx8D3b2O6w0idhuKBe"),
        (DateCase::Aug, "PL1J-6JOckZtFFQeWx-ZC0ubpJCEWmGWRx"),
        (DateCase::Sep, "PL1J-6JOckZtHVs0JhBW_qfsW-dtXuM0mQ"),
        (DateCase::Oct, "PL1J-6JOckZtE4g-XgZkL_N0kkoKui5Eys"),
        (DateCase::Nov, "PL1J-6JOckZtEzjMUEyPyPpG836pjeIapw"),
        (DateCase::Dec, "PL1J-6JOckZtHo91uApeb10Qlf2XhkfM-9"),
    ];

    let rp = RustyPipe::new();
    let collected_dates = stream::iter(LANGUAGES)
        .map(|lang| {
            println!("{lang}");
            let rp = rp.clone();
            async move {
                let mut map: BTreeMap<DateCase, String> = BTreeMap::new();

                for (case, pl_id) in cases {
                    let playlist = rp.query().lang(lang).playlist(pl_id).await?;
                    let date = playlist
                        .last_update_txt
                        .with_context(|| format!("{lang}-{case:?}: no update date"))?;
                    map.insert(case, date);
                }

                anyhow::Ok((lang, map))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect::<BTreeMap<_, _>>()
        .await?;

    util::write_json(&json_path, &collected_dates)
}

/// Sample dates (year, month, day) of the playlists in [`collect_dates`], in month order
const MONTH_SAMPLES: [(DateCase, (u32, u32, u32)); 12] = [
    (DateCase::Jan, (2020, 1, 3)),
    (DateCase::Feb, (2016, 2, 7)),
    (DateCase::Mar, (2015, 3, 9)),
    (DateCase::Apr, (2017, 4, 2)),
    (DateCase::May, (2014, 5, 22)),
    (DateCase::Jun, (2014, 6, 28)),
    (DateCase::Jul, (2014, 7, 2)),
    (DateCase::Aug, (2015, 8, 23)),
    (DateCase::Sep, (2018, 9, 16)),
    (DateCase::Oct, (2014, 10, 31)),
    (DateCase::Nov, (2016, 11, 3)),
    (DateCase::Dec, (2021, 12, 24)),
];

/// Add the words of a date text to the map. A word that is already there occurs in more than
/// one text, so it does not identify any of them and gets the value 0.
fn add_words(words: &mut BTreeMap<String, u8>, text: &str, n: u8) {
    for word in util::filter_datestr(text).split_whitespace() {
        words
            .entry(word.to_owned())
            .and_modify(|e| *e = 0)
            .or_insert(n);
    }
}

/// Get the order of the date components (Y, M, D) in a text showing the given date
fn number_order(text: &str, (year, month, day): (u32, u32, u32)) -> Result<String> {
    let mut order = String::new();
    for n in util::parse_numeric_vec::<u32>(text) {
        order.push(if n == year {
            'Y'
        } else if n == month {
            'M'
        } else if n == day {
            'D'
        } else {
            bail!("invalid number {n} in {text}")
        });
    }
    Ok(order)
}

/// Attempt to parse the dates collected by `collect-playlist-dates`
/// and write the results to `dictionary.json`.
///
/// The ND (no digit) tokens (today, tomorrow) of some languages cannot be
/// parsed automatically and require manual work. New ones are printed.
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "playlist_samples.json");
    let collected_dates: CollectedDates = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    add_samples(&mut dict, &collected_dates)?;
    util::write_dict(dict)
}

/// Add the words found in the samples to the dictionary.
///
/// Words that are already there stay: most month names, the weekdays and "last week" come
/// from other sources, and some words were added by hand.
fn add_samples(dict: &mut Dictionary, collected_dates: &CollectedDates) -> Result<()> {
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let mut datestr_tables = vec![util::get_sample(collected_dates, &lang)?];
        for equivalent in &dict_entry.equivalent {
            datestr_tables.push(util::get_sample(collected_dates, equivalent)?);
        }

        let mut num_order = String::new();

        let collect_nd_tokens = !matches!(
            lang,
            // ND tokens of these languages must be edited manually
            Language::Ja | Language::ZhCn | Language::ZhHk | Language::ZhTw
        );

        for datestr_table in &datestr_tables {
            let get_text = |case: DateCase| {
                util::get_sample(datestr_table, &case).with_context(|| lang.to_string())
            };

            // Today/Yesterday
            let mut td_words = BTreeMap::new();
            add_words(&mut td_words, get_text(DateCase::Today)?, 1);
            add_words(&mut td_words, get_text(DateCase::Yesterday)?, 2);
            add_words(&mut td_words, get_text(DateCase::Ago)?, 0);
            add_words(&mut td_words, get_text(DateCase::Jan)?, 0);

            // Absolute dates (Jan 3, 2020)
            let mut month_words = BTreeMap::new();
            for (month, (case, date)) in (1u8..).zip(MONTH_SAMPLES) {
                let datestr = get_text(case)?;

                let this_num_order = number_order(datestr, date)?;
                if num_order.is_empty() {
                    num_order = this_num_order;
                } else {
                    ensure!(
                        this_num_order == num_order,
                        "{lang}: date order {this_num_order} in {datestr}, {num_order} before"
                    );
                }

                add_words(&mut month_words, datestr, month);
            }

            for (word, month) in month_words {
                if month != 0 {
                    dict_entry.months.insert(word, month);
                }
            }

            if collect_nd_tokens {
                for (word, n) in td_words {
                    let token = match n {
                        // Today
                        1 => "0D",
                        // Yesterday
                        2 => "1D",
                        _ => continue,
                    };
                    let is_known = dict_entry
                        .timeago_nd_tokens
                        .iter()
                        .any(|(known, value)| *known == word && value == token);
                    if !is_known {
                        println!(
                            "INFO: {lang} has a new nd_token `{word}`: {token}. Check manually."
                        );
                        dict_entry.timeago_nd_tokens.insert(word, token.to_owned());
                    }
                }
            }
        }
        dict_entry.date_order = num_order;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_do_not_remove_other_words() {
        let json_path = path!(*DICT_DIR / "playlist_samples.json");
        let collected_dates: CollectedDates = util::read_json(&json_path).unwrap();
        let before = util::read_dict().unwrap();
        let mut dict = util::read_dict().unwrap();

        add_samples(&mut dict, &collected_dates).unwrap();

        for (lang, entry) in &before {
            for (word, month) in &entry.months {
                assert_eq!(dict[lang].months.get(word), Some(month), "{lang}: {word}");
            }
            for (word, token) in entry.timeago_nd_tokens.iter() {
                assert!(
                    dict[lang]
                        .timeago_nd_tokens
                        .iter()
                        .any(|(w, t)| w == word && t == token),
                    "{lang}: `{word}` is gone"
                );
            }
        }
    }
}
