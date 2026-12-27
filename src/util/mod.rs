//! Helpers used by the whole crate

mod base64;
mod bounded;
mod cookies;
mod date;
mod escape;
mod identifiers;
mod numbers;
mod protobuf;
mod random;
mod redacted;
mod split_tokens;
mod strings;
mod try_remove;
mod urls;
mod visitor_data;

pub mod dictionary;
pub mod timeago;

#[cfg(test)]
pub(crate) mod tests;

pub use base64::{b64_decode, b64_encode};
pub use bounded::read_text;
pub use cookies::parse_netscape_cookies;
pub use date::{last_weekday, now_sec, shift_months, shift_weeks_monday, shift_years};
pub use escape::{
    escape_html, escape_html_append, escape_markdown, escape_markdown_append, escape_markdown_url,
};
pub(crate) use identifiers::is_ytm;
#[cfg(feature = "userdata")]
pub use identifiers::map_internal_playlist_err;
pub use identifiers::{
    country_from_name, ALBUM_ID_REGEX, ARTIST_DISCOGRAPHY_PREFIX, CHANNEL_HANDLE_REGEX,
    CHANNEL_ID_REGEX, DOT_SEPARATOR, PLAYLIST_ID_ALBUM_PREFIX, PLAYLIST_ID_REGEX,
    PODCAST_EPISODE_PREFIX, PODCAST_PLAYLIST_PREFIX, USER_PLAYLIST_IDS, VANITY_PATH_REGEX,
    VARIOUS_ARTISTS, VIDEO_ID_REGEX,
};
pub use numbers::{
    div_ceil, parse_large_numstr, parse_large_numstr_or_warn, parse_numeric, parse_numeric_or_warn,
    parse_numeric_vec, parse_video_length,
};
pub use protobuf::{string_from_pb, ProtoBuilder};
pub use random::{generate_content_playback_nonce, random_uuid, retry_delay};
pub(crate) use redacted::debug_redacted;
pub use redacted::Redacted;
pub use split_tokens::{lang_by_char, SplitTokens};
pub use strings::{get_cg_from_regex, strip_prefix};
pub use try_remove::TryRemove;
pub use urls::{parse_start_time, sanitize_yt_url, url_to_params, video_id_from_thumbnail_url};
pub use visitor_data::VisitorDataCache;
