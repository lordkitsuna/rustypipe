//! Items of lists: search results, recommendations, history

use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::util;

use super::paginator::Paginator;
use super::{ChannelTag, Thumbnail, Verification};

/// YouTube search result
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchResult<T> {
    /// Search result items
    pub items: Paginator<T>,
    /// Corrected search query
    ///
    /// If the search term containes a typo, YouTube instead searches
    /// for the corrected search term and displays it on top of the
    /// search results page.
    pub corrected_query: Option<String>,
    /// YouTube visitor data ID
    pub visitor_data: Option<String>,
}

util::debug_redacted!(
    SearchResult<T>,
    shown: [items, corrected_query],
    secret: [visitor_data]
);

/// YouTube item (Video/Channel/Playlist)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum YouTubeItem {
    /// YouTube video item
    Video(VideoItem),
    /// YouTube playlist item
    Playlist(PlaylistItem),
    /// YouTube channel item
    Channel(ChannelItem),
}

/// YouTube video list item (from search results, recommendations, playlists)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "public fields; each is an independent badge of the item"
)]
pub struct VideoItem {
    /// Unique YouTube video ID
    pub id: String,
    /// Video title
    pub name: String,
    /// Video duration in seconds.
    ///
    /// Is [`None`] for livestreams.
    pub duration: Option<u32>,
    /// Video thumbnail
    pub thumbnail: Vec<Thumbnail>,
    /// Channel of the video
    pub channel: Option<ChannelTag>,
    /// Video publishing date.
    ///
    /// [`None`] if the date could not be parsed.
    #[serde(with = "time::serde::rfc3339::option")]
    pub publish_date: Option<OffsetDateTime>,
    /// Textual video publish date (e.g. `11 months ago`, depends on language)
    ///
    /// Is [`None`] for livestreams and upcoming videos.
    pub publish_date_txt: Option<String>,
    /// View count
    ///
    /// [`None`] if it could not be extracted.
    pub view_count: Option<u64>,
    /// Is the video an active livestream?
    pub is_live: bool,
    /// Is the video a YouTube Short video (vertical and <60s)?
    pub is_short: bool,
    /// Is the video announced, but not released yet (YouTube Premiere)?
    pub is_upcoming: bool,
    /// Abbreviated video description
    pub short_description: Option<String>,
    /// Is the video for channel members only (members-only badge; also
    /// shown while a "members first" video is in early access)?
    ///
    /// Absent in data serialized before this field existed.
    #[serde(default)]
    pub is_members_only: bool,
    /// What the item's link carries besides the video ID, for
    /// [`RustyPipeQuery::get_watch_from_link`](crate::client::RustyPipeQuery::get_watch_from_link)
    ///
    /// [`None`] for Shorts (their links do not lead to the watch page) and in
    /// data serialized before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_link: Option<WatchLink>,
}

/// What a link to a video's watch page carries besides the video ID
///
/// The browser repeats both values when the link is clicked. They belong to the
/// answer they came with: only use them for requests of the same login.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct WatchLink {
    /// The link's `watchEndpoint.playerParams` (only some links have one)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_params: Option<String>,
    /// The link's `clickTrackingParams`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click_tracking_params: Option<String>,
}

util::debug_redacted!(
    WatchLink,
    shown: [],
    secret: [player_params, click_tracking_params]
);

impl WatchLink {
    /// Create a link from its values, e.g. after storing them elsewhere
    #[must_use]
    pub fn new(player_params: Option<String>, click_tracking_params: Option<String>) -> Self {
        Self {
            player_params,
            click_tracking_params,
        }
    }
}

/// YouTube channel list item (from search results)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChannelItem {
    /// Unique YouTube channel ID
    pub id: String,
    /// Channel name
    pub name: String,
    /// YouTube channel handle (e.g. `@EEVblog`)
    pub handle: Option<String>,
    /// Channel avatar/profile picture
    pub avatar: Vec<Thumbnail>,
    /// Channel verification mark
    pub verification: Verification,
    /// Approximate number of subscribers
    ///
    /// [`None`] if hidden by the owner or not present.
    pub subscriber_count: Option<u64>,
    /// Number of videos
    ///
    /// [`None`] if YouTube does not state it, as in the layout with a handle.
    pub video_count: Option<u64>,
    /// Abbreviated channel description
    pub short_description: String,
}

/// YouTube playlist list item (from search results)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaylistItem {
    /// Unique YouTube playlist ID (e.g. `PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ`)
    pub id: String,
    /// Playlist name
    pub name: String,
    /// Playlist thumbnail
    pub thumbnail: Vec<Thumbnail>,
    /// Channel of the playlist
    pub channel: Option<ChannelTag>,
    /// Number of playlist videos
    pub video_count: Option<u64>,
}

/// YouTube video identifier
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoId {
    /// Video ID
    pub id: String,
    /// Video title
    pub name: String,
}

/// YouTube playback history entry
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryItem<T> {
    /// History item
    pub item: T,
    /// Playback date
    pub playback_date: Option<Date>,
    /// Textual playback date
    pub playback_date_txt: Option<String>,
}
