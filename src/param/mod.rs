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
