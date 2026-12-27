//! Parsing and cleaning URLs

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use url::Url;

use crate::error::Error;

/// Split an URL into its base string and parameter map
///
/// Example:
///
/// `example.com/api?k1=v1&k2=v2 => example.com/api; {k1: v1, k2: v2}`
pub fn url_to_params(url: &str) -> Result<(Url, BTreeMap<String, String>), Error> {
    // The error does not repeat the URL, which may be a signed stream URL
    let mut parsed_url =
        Url::parse(url).map_err(|e| Error::Other(format!("could not parse url: {e}").into()))?;
    let url_params: BTreeMap<String, String> = parsed_url
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

    parsed_url.set_query(None);

    Ok((parsed_url, url_params))
}

/// Parse the start time of a video link in seconds: `90`, `90s` or `1h2m3s`
pub fn parse_start_time(txt: &str) -> Option<u32> {
    let mut seconds = 0_u32;
    let mut rest = txt;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (number, unit) = rest.split_at(end);
        let number = number.parse::<u32>().ok()?;
        let factor = match unit.chars().next() {
            Some('h') => 3600,
            Some('m') => 60,
            Some('s') | None => 1,
            Some(_) => return None,
        };
        seconds = seconds.checked_add(number.checked_mul(factor)?)?;
        // All units have one byte
        rest = unit.get(1..).unwrap_or_default();
    }
    (!txt.is_empty()).then_some(seconds)
}

/// Convert YouTube redirect URLs (`https://www.youtube.com/redirect?`) into regular URLs.
///
/// Also strips google analytics tracking parameters
/// (`utm_source`, `utm_medium`, `utm_campaign`, `utm_content`) because google analytics is bad.
pub fn sanitize_yt_url(url: &str) -> String {
    fn try_sanitize_yt_url(url: &str) -> Option<String> {
        let mut parsed_url = Url::parse(url).ok()?;

        // Convert redirect url
        if parsed_url.host_str().unwrap_or_default() == "www.youtube.com"
            && parsed_url.path() == "/redirect"
        {
            if let Some((_, url)) = parsed_url.query_pairs().find(|(k, _)| k == "q") {
                parsed_url = Url::parse(url.as_ref()).ok()?;
            }
        }

        // Remove GA tracking params. The others keep their exact text: encoding them anew
        // would turn `?page` into `?page=`, which is another address to some servers.
        if let Some(query) = parsed_url.query() {
            let kept = query
                .split('&')
                .filter(|param| {
                    let name = param.split('=').next().unwrap_or_default();
                    !matches!(
                        name,
                        "utm_source" | "utm_medium" | "utm_campaign" | "utm_content"
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            // No query at all if nothing is left, to prevent urls from ending with /?
            parsed_url.set_query((!kept.is_empty()).then_some(kept.as_str()));
        }
        Some(parsed_url.to_string())
    }

    try_sanitize_yt_url(url).unwrap_or_else(|| url.to_string())
}

pub fn video_id_from_thumbnail_url(url: &str) -> Option<String> {
    static URL_REGEX: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"^https://i.ytimg.com/vi/([A-Za-z0-9_-]{11})/").expect("valid pattern")
    });
    URL_REGEX
        .captures(url)
        .and_then(|cap| cap.get(1).map(|x| x.as_str().to_owned()))
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("https://example.com/?page", "https://example.com/?page")]
    #[case(
        "https://example.com/?a=b%20c&d=e:f",
        "https://example.com/?a=b%20c&d=e:f"
    )]
    #[case("https://example.com/?page&utm_source=x", "https://example.com/?page")]
    #[case("https://example.com/?utm_source=x#top", "https://example.com/#top")]
    fn sanitized_urls_keep_their_parameters(#[case] url: &str, #[case] expected: &str) {
        assert_eq!(sanitize_yt_url(url), expected);
    }

    #[rstest]
    #[case("90", Some(90))]
    #[case("90s", Some(90))]
    #[case("1m30s", Some(90))]
    #[case("1h2m3s", Some(3723))]
    #[case("2h", Some(7200))]
    #[case("", None)]
    #[case("s", None)]
    #[case("1x", None)]
    #[case("1ä", None)]
    #[case("99999999h", None)]
    fn start_times(#[case] txt: &str, #[case] expected: Option<u32>) {
        assert_eq!(parse_start_time(txt), expected);
    }
}
