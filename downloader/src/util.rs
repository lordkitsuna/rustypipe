use std::collections::BTreeMap;

use reqwest::Url;

use crate::DownloadError;

/// Split an URL into its base string and parameter map
///
/// Example:
///
/// `example.com/api?k1=v1&k2=v2 => example.com/api; {k1: v1, k2: v2}`
pub fn url_to_params(url: &str) -> Result<(Url, BTreeMap<String, String>), DownloadError> {
    // Stream URLs are signed, so the error does not contain them
    let mut parsed_url = Url::parse(url)
        .map_err(|e| DownloadError::Other(format!("could not parse url: {e}").into()))?;
    let url_params: BTreeMap<String, String> = parsed_url
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

    parsed_url.set_query(None);

    Ok((parsed_url, url_params))
}

/// Whether an address that came from a server may be requested
///
/// Local services are out of reach: they have an IP address or a bare name, or cannot show a
/// certificate for the name that led to them.
pub fn is_public_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.domain().is_some_and(|domain| {
            let domain = domain.trim_end_matches('.');
            domain.contains('.') && !domain.ends_with(".localhost")
        })
}

/// Parse an address that came from a server, an error if it must not be requested
pub fn parse_public_url(url: &str) -> Result<Url, DownloadError> {
    // The errors do not contain the URL, since stream URLs are signed
    let url = Url::parse(url)
        .map_err(|e| DownloadError::Other(format!("could not parse url: {e}").into()))?;
    if !is_public_url(&url) {
        return Err(DownloadError::Source(
            "the url is not a public https address".into(),
        ));
    }
    Ok(url)
}

/// Remove control characters: a terminal takes them as commands
#[cfg(feature = "indicatif")]
pub fn without_controls(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "indicatif")]
    #[test]
    fn controls_are_removed() {
        assert_eq!(
            without_controls("a\u{1b}]0;title\u{7} \u{9b}2Jb\r\nc é猫"),
            "a]0;title 2Jbc é猫"
        );
    }

    #[test]
    fn only_public_urls() {
        parse_public_url("https://rr1---sn-abc.googlevideo.com/videoplayback?sig=a").unwrap();
        for url in [
            "http://rr1---sn-abc.googlevideo.com/videoplayback?sig=secret",
            "https://127.0.0.1/?sig=secret",
            "https://2130706433/?sig=secret",
            "https://[::1]/?sig=secret",
            "https://localhost/?sig=secret",
            "https://localhost./?sig=secret",
            "https://a.localhost/?sig=secret",
            "https://router/?sig=secret",
            "file:///secret",
            "",
        ] {
            let error = parse_public_url(url).unwrap_err().to_string();
            assert!(!error.contains("secret"), "got {error}");
        }
    }
}
