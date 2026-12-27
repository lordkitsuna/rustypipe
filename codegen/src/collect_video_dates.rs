use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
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

    let mut en_strings_uniq: HashSet<&str> = HashSet::new();
    let mut uniq_ids: HashSet<usize> = HashSet::new();

    for (n, s) in lang_strings[&Language::En].iter().enumerate() {
        if en_strings_uniq.insert(s) {
            uniq_ids.insert(n);
        }
    }

    let strings_map = lang_strings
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
        .collect::<BTreeMap<_, _>>();

    util::write_json(&json_path, &strings_map)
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
