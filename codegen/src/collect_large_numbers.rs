use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::IntErrorKind;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use once_cell::sync::Lazy;
use path_macro::path;
use regex::Regex;
use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use rustypipe::param::{Language, LANGUAGES};
use serde::Deserialize;

use crate::model::{Channel, ContinuationResponse, QBrowse, QCont, RichItemRendererWrap, TextRuns};
use crate::util::{self, DICT_DIR};

type CollectedNumbers = BTreeMap<Language, BTreeMap<String, u64>>;

/// Collect video view count texts in every supported language
/// and add them to `testfiles/dict/large_number_samples.json`.
///
/// YouTube's API outputs subscriber and view counts only in a
/// approximated format (e.g *880K subscribers*), which varies
/// by language.
///
/// To parse these numbers correctly we need to collect textual numbers
/// of different orders of magnitude in every language. This script extracts
/// the view count texts from the most popular videos of different channels.
///
/// We extract these instead of subscriber counts because the YouTube API
/// outputs view counts both in approximated and exact format, so we can use
/// the exact counts to figure out the tokens.
pub async fn collect_large_numbers(concurrency: usize) -> Result<()> {
    let json_path = path!(*DICT_DIR / "large_number_samples.json");
    let mut samples: CollectedNumbers = util::read_json(&json_path)?;
    let rp = RustyPipe::new();

    let channels = [
        "UCq-Fj5jknLsUf-MWSy4_brA", // 10e8 (241M)
        "UCcdwLMPsaU2ezNSJU1nFoBQ", // 10e7 (67M)
        "UC6mIxFTvXkWQVEHPsEdflzQ", // 10e6 (1.8M)
        "UCD0y51PJfvkZNe3y3FR5riw", // 10e5 (126K)
        "UCNcN0dW43zE0Om3278fjY8A", // 10e4 (33K)
        "UC0QEucPrn0-Ddi3JBTcs5Kw", // 10e3 (5K)
        "UCXvtcj9xUQhaqPaitFf2DqA", // (275)
        "UCq-XMc01T641v-4P3hQYJWg", // (695)
        "UCaZL4eLD7a30Fa8QI-sRi_g", // (31K)
        "UCO-dylEoJozPTxGYd8fTQxA", // (5)
        "UCQXYK94vDqOEkPbTCyL0OjA", // (1)
    ];

    // YTM outputs the subscriber count in a shortened format in some languages
    let music_channels = [
        "UC_1N84buVNgR_-3gDZ9Jtxg", // 10e8 (158M)
        "UCRw0x9_EfawqmgDI2IgQLLg", // 10e7 (29M)
        "UChWu2clmvJ5wN_0Ic5dnqmw", // 10e6 (1.9M)
        "UCOYiPDuimprrGHgFy4_Fw8Q", // 10e5 (149K)
        "UC8nZf9WyVIxNMly_hy2PTyQ", // 10e4 (17K)
        "UCaltNL5XvZ7dKvBsBPi-gqg", // 10e3 (8K)
    ];

    // Build a lookup table for the channel's subscriber counts
    let subscriber_counts: Arc<BTreeMap<String, u64>> = stream::iter(channels)
        .map(|c| {
            let rp = rp.query();
            async move {
                let subscriber_count = get_channel(&rp, c).await?.subscriber_count;

                let n = util::parse_largenum_en(&subscriber_count)
                    .with_context(|| format!("{c}: invalid number `{subscriber_count}`"))?;
                anyhow::Ok((c.to_owned(), n))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect::<BTreeMap<_, _>>()
        .await?
        .into();

    let music_subscriber_counts: Arc<BTreeMap<String, u64>> = stream::iter(music_channels)
        .map(|c| {
            let rp = rp.query();
            async move {
                let subscriber_count = music_channel_subscribers(&rp, c).await?;

                let n = util::parse_largenum_en(&subscriber_count)
                    .with_context(|| format!("{c}: invalid number `{subscriber_count}`"))?;
                anyhow::Ok((c.to_owned(), n))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect::<BTreeMap<_, _>>()
        .await?
        .into();

    let collected_numbers: CollectedNumbers = stream::iter(LANGUAGES)
        .map(|lang| {
            let rp = rp.query().lang(lang);
            let subscriber_counts = subscriber_counts.clone();
            let music_subscriber_counts = music_subscriber_counts.clone();
            async move {
                let mut entry = BTreeMap::new();

                for (n, ch_id) in channels.iter().enumerate() {
                    let channel = get_channel(&rp, ch_id)
                        .await
                        .with_context(|| format!("{lang}-{n}"))?;

                    for (num, txt) in channel.view_counts {
                        entry.insert(txt, num);
                    }
                    entry.insert(channel.subscriber_count, subscriber_counts[*ch_id]);

                    println!("collected {lang}-{n}");
                }

                for (n, ch_id) in music_channels.iter().enumerate() {
                    let subscriber_count = music_channel_subscribers(&rp, ch_id)
                        .await
                        .with_context(|| format!("{lang}-music-{n}"))?;
                    entry.insert(subscriber_count, music_subscriber_counts[*ch_id]);
                    println!("collected {lang}-music-{n}");
                }

                anyhow::Ok((lang, entry))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect()
        .await?;

    add_numbers(&mut samples, collected_numbers);
    util::write_json(&json_path, &samples)
}

/// Add the collected numbers to the samples, which also contain texts added by hand
fn add_numbers(samples: &mut CollectedNumbers, collected: CollectedNumbers) {
    for (lang, numbers) in collected {
        samples.entry(lang).or_default().extend(numbers);
    }
}

/// Find out whether a language uses commas instead of points as decimal separators
fn uses_comma_decimal(samples: &BTreeMap<String, u64>) -> Result<bool> {
    static POINT_REGEX: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"\d(\.|,)\d{1,3}(?:\D|$)").expect("valid regex literal"));

    for (txt, val) in samples {
        if let Some(captures) = POINT_REGEX.captures(txt) {
            let num_all = util::parse_numeric::<u64>(txt)
                .with_context(|| format!("could not parse `{txt}`"))?;
            // If the number parsed from all digits has the same order of
            // magnitude as the actual number, it must be a separator.
            // Otherwise it is a decimal point
            return Ok((get_mag(num_all) == get_mag(*val)) ^ (&captures[1] == ","));
        }
    }
    bail!("no sample with a decimal point or separator")
}

/// Attempt to parse the numbers collected by `collect-large-numbers`
/// and write the results to `dictionary.json`.
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "large_number_samples.json");
    let collected_nums: CollectedNumbers = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let mut e_langs = dict_entry.equivalent.clone();
        e_langs.push(lang);

        let comma_decimal = uses_comma_decimal(util::get_sample(&collected_nums, &lang)?)
            .with_context(|| lang.to_string())?;

        let decimal_point = if comma_decimal { "," } else { "." };

        // Search for tokens

        // This map holds all the tokens we encounter while parsing the language
        // If a new token is found, it is stored in this map with the derived order of
        // magnitude.
        // If the token is found again with a different derived order of magnitude,
        // its value in the map is set to None.
        let mut found_tokens: HashMap<String, Option<u8>> = HashMap::new();
        let mut found_nd_tokens: HashMap<String, Option<u8>> = HashMap::new();

        let mut insert_token = |token: String, mag: u8| {
            let found_token = found_tokens.entry(token).or_insert(match mag {
                0 => None,
                x => Some(x),
            });

            if let Some(f) = found_token {
                if *f != mag {
                    *found_token = None;
                }
            }
        };

        let mut insert_nd_token = |token: String, n: Option<u8>| {
            let found_token = found_nd_tokens.entry(token).or_insert(n);

            if let Some(f) = found_token {
                if Some(*f) != n {
                    *found_token = None;
                }
            }
        };

        for lang in e_langs {
            let entry = util::get_sample(&collected_nums, &lang)?;

            for (txt, val) in entry {
                let filtered = util::filter_largenumstr(txt);
                let mag = get_mag(*val);

                let tokens: Vec<String> = if dict_entry.by_char || lang == Language::Ko {
                    filtered.chars().map(|c| c.to_string()).collect()
                } else {
                    filtered
                        .split_whitespace()
                        .map(std::string::ToString::to_string)
                        .collect()
                };

                let before_point = txt
                    .split_once(decimal_point)
                    .map_or(txt.as_str(), |(before, _)| before);
                match util::parse_numeric::<u64>(before_point) {
                    Ok(num_before_point) => {
                        let mag_before_point = get_mag(num_before_point);
                        let mut mag_remaining =
                            mag.checked_sub(mag_before_point).with_context(|| {
                                format!("{lang}: `{txt}` shows more than its value {val}")
                            })?;

                        for t in &tokens {
                            // These tokens are correct in all languages
                            // and are used to parse combined prefixes like `1.1K crore` (en-IN)
                            let known_tmag: u8 = if t.len() == 1 {
                                match t.as_str() {
                                    "K" | "k" => 3,
                                    // 'm' means 10^3 in Catalan, 'B' means 10^3 in Turkish
                                    // 'M' means 10^9 in Indonesian
                                    _ => 0,
                                }
                            } else {
                                0
                            };

                            // K/M/B
                            if known_tmag > 0 {
                                mag_remaining =
                                    mag_remaining.checked_sub(known_tmag).with_context(|| {
                                        format!("{lang}: `{t}` in `{txt}` does not fit {val}")
                                    })?;
                            } else {
                                insert_token(t.clone(), mag_remaining);
                            }
                            insert_nd_token(t.clone(), None);
                        }
                    }
                    Err(e) => {
                        if matches!(e.kind(), IntErrorKind::Empty) {
                            // Text does not contain any digits, search for nd_tokens
                            let n = u8::try_from(*val).with_context(|| {
                                format!("{lang}: value {val} of `{txt}` is too large")
                            })?;
                            for t in &tokens {
                                insert_nd_token(t.clone(), Some(n));
                            }
                        } else {
                            return Err(e).with_context(|| format!("{lang}: invalid text `{txt}`"));
                        }
                    }
                }
            }
        }

        // Insert collected data into dictionary
        dict_entry.number_tokens = found_tokens
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k, v)))
            .collect();
        dict_entry.number_nd_tokens = found_nd_tokens
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k, v)))
            .collect();
        dict_entry.comma_decimal = comma_decimal;

        // Check for duplicates
        let mut uniq = HashSet::new();
        if !dict_entry.number_tokens.values().all(|x| uniq.insert(x)) {
            println!("Warning: collected duplicate tokens for {lang}");
        }
        let mut uniq = HashSet::new();
        if !dict_entry.number_nd_tokens.values().all(|x| uniq.insert(x)) {
            println!("Warning: collected duplicate nd_tokens for {lang}");
        }
    }

    util::write_dict(dict)
}

/// Get the order of magnitude of a number (0 for the number 0)
fn get_mag(n: u64) -> u8 {
    u8::try_from(n.checked_ilog10().unwrap_or(0)).expect("a u64 has at most 20 digits")
}

/*
YouTube Music channel data
*/

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MusicChannel {
    header: MusicHeader,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MusicHeader {
    #[serde(alias = "musicVisualHeaderRenderer")]
    music_immersive_header_renderer: MusicHeaderRenderer,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MusicHeaderRenderer {
    subscription_button: SubscriptionButton,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionButton {
    subscribe_button_renderer: SubscriptionButtonRenderer,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionButtonRenderer {
    subscriber_count_text: TextRuns,
}

#[derive(Debug)]
struct ChannelData {
    view_counts: BTreeMap<u64, String>,
    subscriber_count: String,
}

/// Get the view count of a video and its approximated text.
///
/// Videos without views have a text without a number (`No views`).
fn view_count(item: &RichItemRendererWrap) -> (u64, String) {
    let video = &item.rich_item_renderer.content.video_renderer;
    (
        util::parse_numeric(&video.view_count_text.text).unwrap_or_default(),
        video.short_view_count_text.text.clone(),
    )
}

async fn get_channel(query: &RustyPipeQuery, channel_id: &str) -> Result<ChannelData> {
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

    let tab = &channel
        .contents
        .two_column_browse_results_renderer
        .tabs
        .first()
        .context("no video tab")?
        .tab_renderer
        .content
        .rich_grid_renderer;

    let popular_token = tab.header.as_ref().and_then(|h| {
        h.feed_filter_chip_bar_renderer.contents.get(1).map(|c| {
            c.chip_cloud_chip_renderer
                .navigation_endpoint
                .continuation_command
                .token
                .clone()
        })
    });

    let mut view_counts: BTreeMap<u64, String> = tab.contents.iter().map(view_count).collect();

    if let Some(popular_token) = popular_token {
        let resp = query
            .raw(
                ClientType::Desktop,
                "browse",
                &QCont {
                    continuation: &popular_token,
                },
            )
            .await?;

        let continuation = serde_json::from_str::<ContinuationResponse>(&resp)?;

        for action in &continuation.on_response_received_actions {
            let items = &action.reload_continuation_items_command.continuation_items;
            view_counts.extend(items.iter().map(view_count));
        }
    }

    Ok(ChannelData {
        view_counts,
        subscriber_count: channel
            .header
            .c4_tabbed_header_renderer
            .subscriber_count_text
            .text,
    })
}

async fn music_channel_subscribers(query: &RustyPipeQuery, channel_id: &str) -> Result<String> {
    let resp = query
        .raw(
            ClientType::DesktopMusic,
            "browse",
            &QBrowse {
                browse_id: channel_id,
                params: None,
            },
        )
        .await?;

    let channel = serde_json::from_str::<MusicChannel>(&resp)?;
    channel
        .header
        .music_immersive_header_renderer
        .subscription_button
        .subscribe_button_renderer
        .subscriber_count_text
        .runs
        .into_iter()
        .next()
        .map(|t| t.text)
        .ok_or_else(|| anyhow::anyhow!("no text"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn video(view_count_text: &str, short_view_count_text: &str) -> RichItemRendererWrap {
        serde_json::from_value(json!({"richItemRenderer": {"content": {"videoRenderer": {
            "viewCountText": {"simpleText": view_count_text},
            "shortViewCountText": {"simpleText": short_view_count_text},
            "lengthText": {
                "accessibility": {"accessibilityData": {"label": "1 minute"}},
                "simpleText": "1:00",
            },
        }}}}))
        .unwrap()
    }

    #[test]
    fn view_count_of_videos() {
        assert_eq!(
            view_count(&video("24,194 views", "24K views")),
            (24_194, "24K views".to_owned())
        );
        assert_eq!(
            view_count(&video("No views", "No views")),
            (0, "No views".to_owned())
        );
    }

    #[test]
    fn collected_numbers_are_added() {
        let numbers = |n: &[(&str, u64)]| -> BTreeMap<String, u64> {
            n.iter().map(|(txt, n)| ((*txt).to_owned(), *n)).collect()
        };
        let mut samples = CollectedNumbers::from([(
            Language::Is,
            numbers(&[("1 áhorf", 1), ("Eitt vídeó", 1)]),
        )]);
        let collected = CollectedNumbers::from([
            (Language::Is, numbers(&[("2 áhorf", 2)])),
            (Language::De, numbers(&[("3 Aufrufe", 3)])),
        ]);

        add_numbers(&mut samples, collected);

        assert_eq!(
            samples[&Language::Is],
            numbers(&[("1 áhorf", 1), ("2 áhorf", 2), ("Eitt vídeó", 1)])
        );
        assert_eq!(samples[&Language::De], numbers(&[("3 Aufrufe", 3)]));
    }

    #[test]
    fn magnitude() {
        assert_eq!(get_mag(0), 0);
        assert_eq!(get_mag(9), 0);
        assert_eq!(get_mag(1000), 3);
        assert_eq!(get_mag(u64::MAX), 19);
    }
}
