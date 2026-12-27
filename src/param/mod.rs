//! # Query parameters
//!
//! This module contains structs and enums used as input parameters
//! for the functions in RustyPipe.

mod listing;
mod locale;
mod stream_filter;

pub mod search_filter;

pub use listing::{AlbumFilter, AlbumOrder, ChannelOrder, ChannelVideoTab};
pub use locale::{Country, Language, COUNTRIES, LANGUAGES};
pub(crate) use stream_filter::cmp_bitrate;
pub use stream_filter::StreamFilter;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::Language;

    #[test]
    fn language_codes_have_a_longest_length() {
        assert_eq!("de-DE".parse::<Language>().unwrap(), Language::De);
        let start = Instant::now();
        assert!("x-".repeat(500_000).parse::<Language>().is_err());
        assert!(start.elapsed() < Duration::from_secs(1), "took too long");
    }
}
