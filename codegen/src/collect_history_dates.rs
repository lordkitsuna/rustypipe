use std::collections::BTreeMap;

use anyhow::{Context, Result};
use path_macro::path;
use rustypipe::client::RustyPipe;
use rustypipe::model::HistoryItem;
use rustypipe::param::{Language, LANGUAGES};

use crate::util::{self, DICT_DIR};

type CollectedDates = BTreeMap<Language, BTreeMap<String, String>>;

const THIS_WEEK: &str = "this_week";
const LAST_WEEK: &str = "last_week";

/// Client that uses the login stored in the repository root
fn logged_in_client() -> Result<RustyPipe> {
    Ok(RustyPipe::builder()
        .storage_dir(path!(env!("CARGO_MANIFEST_DIR") / ".."))
        .build()?)
}

/// Get the textual playback date of the history item at the given index
fn playback_date<T>(items: &[HistoryItem<T>], index: usize) -> Result<String> {
    items
        .get(index)
        .with_context(|| format!("history has {} items, need item {index}", items.len()))?
        .playback_date_txt
        .clone()
        .with_context(|| format!("history item {index} has no playback date"))
}

/// Collect the "This week" and "Last week" texts of the YouTube Music history
/// in every language
pub async fn collect_dates_music() -> Result<()> {
    let json_path = path!(*DICT_DIR / "history_date_samples.json");
    let rp = logged_in_client()?;
    let mut res: CollectedDates = util::read_json(&json_path)?;

    for lang in LANGUAGES {
        println!("{lang}");
        let history = rp.query().lang(lang).music_history().await?;

        let entry = res.entry(lang).or_default();
        // The indexes have to be adapted before running
        for (case, index) in [(THIS_WEEK, 0), (LAST_WEEK, 18)] {
            let date = playback_date(&history.items, index).with_context(|| lang.to_string())?;
            entry.insert(case.to_owned(), date);
        }
    }

    util::write_json(&json_path, &res)
}

/// Collect the playback date texts of the YouTube history in every language
pub async fn collect_dates() -> Result<()> {
    let json_path = path!(*DICT_DIR / "history_date_samples.json");
    let rp = logged_in_client()?;
    let mut res: CollectedDates = util::read_json(&json_path)?;

    for lang in LANGUAGES {
        println!("{lang}");
        let history = rp.query().lang(lang).history().await?;

        let entry = res.entry(lang).or_default();
        // The indexes and dates have to be adapted before running
        for (case, index) in [("tuesday", 0), ("0000-01-06", 1), ("2024-12-28", 15)] {
            let date = playback_date(&history.items, index).with_context(|| lang.to_string())?;
            entry.insert(case.to_owned(), date);
        }
    }

    util::write_json(&json_path, &res)
}

/// Write the texts collected by `collect-music-history-dates` to `dictionary.json`
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "history_date_samples.json");
    let collected_dates: CollectedDates = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();
        let dates = util::get_sample(&collected_dates, &lang)?;
        for (case, token) in [(THIS_WEEK, "0Wl"), (LAST_WEEK, "1Wl")] {
            let text = util::get_sample(dates, case).with_context(|| lang.to_string())?;
            dict_entry
                .timeago_nd_tokens
                .insert(util::filter_datestr(text), token.to_owned());
        }
    }

    util::write_dict(dict)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn playback_date_of_short_history() {
        let items: Vec<HistoryItem<u8>> = serde_json::from_value(json!([
            {"item": 1, "playback_date": null, "playback_date_txt": "Today"},
            {"item": 2, "playback_date": null, "playback_date_txt": null},
        ]))
        .unwrap();

        assert_eq!(playback_date(&items, 0).unwrap(), "Today");
        assert!(playback_date(&items, 1).is_err(), "item without a date");
        assert!(playback_date(&items, 18).is_err(), "item out of range");
    }
}
