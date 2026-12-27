//! Constants and checks for YouTube's IDs and names

use once_cell::sync::Lazy;
use regex::Regex;

#[cfg(feature = "userdata")]
use crate::error::{AuthError, Error, ExtractionError};
use crate::param::{Country, COUNTRIES};
use crate::serializer::text::TextComponent;

pub static VIDEO_ID_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]{11}$").expect("valid pattern"));
pub static CHANNEL_ID_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^UC[A-Za-z0-9_-]{22}$").expect("valid pattern"));
pub static PLAYLIST_ID_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:PL|RD|OLAK|UU)[A-Za-z0-9_-]{5,50}$").expect("valid pattern"));
pub static ALBUM_ID_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^MPREb_[A-Za-z0-9_-]{11}$").expect("valid pattern"));
pub static VANITY_PATH_REGEX: Lazy<Regex> = Lazy::new(|| {
    // With the name of a channel tab, if there is one. Paths of URLs are percent-encoded.
    Regex::new(r"^/?(?:(?:c/|user/)?[\w\-%]+|@[\w\-\.·%]+)(?:/\w*)?$").expect("valid pattern")
});
pub static CHANNEL_HANDLE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^@[\w\-\.·]{1,30}$"#).expect("valid pattern"));

/// Separator string for YouTube Music subtitles
pub const DOT_SEPARATOR: &str = " • ";
pub const VARIOUS_ARTISTS: &str = "Various Artists";
pub const PLAYLIST_ID_ALBUM_PREFIX: &str = "OLAK";
pub const ARTIST_DISCOGRAPHY_PREFIX: &str = "MPAD";
pub const PODCAST_PLAYLIST_PREFIX: &str = "MPSP";
pub const PODCAST_EPISODE_PREFIX: &str = "MPED";
/// Builtin user-specific playlists (Watch later, Liked videos, Liked tracks, Episodes for later)
pub static USER_PLAYLIST_IDS: [&str; 4] = ["WL", "LL", "LM", "SE"];

/// Check if a channel name equals "YouTube Music"
/// (the author of original YouTube Music playlists)
pub(crate) fn is_ytm(text: &TextComponent) -> bool {
    if let TextComponent::Text { text, .. } = text {
        text.starts_with("YouTube")
    } else {
        false
    }
}

/// Get the country from its English name
pub fn country_from_name(name: &str) -> Option<Country> {
    COUNTRIES
        .binary_search_by_key(&name, Country::name)
        .ok()
        .map(|i| COUNTRIES[i])
}

/// Map error when fetching an internal playlist
///
/// If no user is logged in, YouTube returns a "NotFound" error. This has to be corrected
/// into a NoLogin error.
#[cfg(feature = "userdata")]
pub fn map_internal_playlist_err(e: Error) -> Error {
    if let Error::Extraction(ExtractionError::NotFound { .. }) = e {
        Error::Auth(AuthError::NoLogin)
    } else {
        e
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("LinusTechTips", true)]
    #[case("/c/My-Channel/videos", true)]
    #[case("user/name", true)]
    #[case("/@some.handle", true)]
    #[case("@handle/shorts", true)]
    #[case("two words", false)]
    #[case("name?", false)]
    #[case("[name]", false)]
    #[case("", false)]
    fn vanity_paths(#[case] path: &str, #[case] expected: bool) {
        assert_eq!(VANITY_PATH_REGEX.is_match(path), expected);
    }
}
