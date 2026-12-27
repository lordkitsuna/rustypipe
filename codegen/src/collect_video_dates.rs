use std::collections::{BTreeMap, HashSet};

use anyhow::{ensure, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use path_macro::path;
use rustypipe::client::{RustyPipe, RustyPipeQuery};
use rustypipe::param::{Language, LANGUAGES};

use crate::util::{self, DICT_DIR};

/// Collect the short publish date texts of channel videos in every language
/// and write them to `testfiles/dict/timeago_samples_short.json`.
pub async fn collect_video_dates(concurrency: usize) -> Result<()> {
    let json_path = path!(*DICT_DIR / "timeago_samples_short.json");
    let rp = RustyPipe::builder()
        .visitor_data("Cgtwel9tMkh2eHh0USiyzc6jBg%3D%3D")
        .build()?;

    let channels = [
        "UCeY0bbntWzzVIaj2z3QigXg",
        "UCcmpeVbSSQlZRvHfdC-CRwg",
        "UC65afEgL62PGFWXY7n6CUbA",
        "UCEOXxzW2vU0P-0THehuIIeg",
    ];

    let mut lang_strings: BTreeMap<Language, Vec<String>> = BTreeMap::new();
    for lang in LANGUAGES {
        println!("{lang}");
        let query = rp.query().lang(lang);
        let strings = stream::iter(channels)
            .map(|id| get_channel_datestrings(&query, id))
            .buffered(concurrency)
            .try_collect::<Vec<_>>()
            .await?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        lang_strings.insert(lang, strings);
    }

    util::write_json(&json_path, &unique_samples(&lang_strings)?)
}

/// Keep only the texts of the videos whose English text is not a repetition.
///
/// The texts are matched by their position, so every language needs the same number of them.
fn unique_samples(
    lang_strings: &BTreeMap<Language, Vec<String>>,
) -> Result<BTreeMap<&Language, Vec<&String>>> {
    let en_strings = &lang_strings[&Language::En];
    for (lang, strings) in lang_strings {
        ensure!(
            strings.len() == en_strings.len(),
            "{lang}: {} dates, but {} in English. Try again.",
            strings.len(),
            en_strings.len()
        );
    }

    let mut en_strings_uniq: HashSet<&str> = HashSet::new();
    let mut uniq_ids: HashSet<usize> = HashSet::new();

    for (n, s) in en_strings.iter().enumerate() {
        if en_strings_uniq.insert(s) {
            uniq_ids.insert(n);
        }
    }

    Ok(lang_strings
        .iter()
        .map(|(lang, strings)| {
            (
                lang,
                strings
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| uniq_ids.contains(n))
                    .map(|(_, s)| s)
                    .collect::<Vec<_>>(),
            )
        })
        .collect())
}

async fn get_channel_datestrings(rp: &RustyPipeQuery, id: &str) -> Result<Vec<String>> {
    let channel = rp.channel_videos(id).await?;

    Ok(channel
        .content
        .items
        .into_iter()
        .filter_map(|itm| itm.publish_date_txt)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|&txt| txt.to_owned()).collect()
    }

    #[test]
    fn samples_of_the_same_videos() {
        let mut lang_strings = BTreeMap::from([
            (Language::En, strings(&["1h ago", "1h ago", "2h ago"])),
            (Language::De, strings(&["vor 1h", "vor 1h", "vor 2h"])),
        ]);
        let samples = unique_samples(&lang_strings).unwrap();
        assert_eq!(samples[&Language::En], ["1h ago", "2h ago"]);
        assert_eq!(samples[&Language::De], ["vor 1h", "vor 2h"]);

        // A video without a date moves all following ones
        lang_strings.insert(Language::De, strings(&["vor 1h", "vor 2h"]));
        assert!(unique_samples(&lang_strings).is_err(), "a date is missing");
    }
}
