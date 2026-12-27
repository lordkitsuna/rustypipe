//! YouTube playlists

use serde::{Deserialize, Serialize};
use time::Date;

use crate::util;

use super::paginator::Paginator;
use super::richtext::RichText;
use super::{ChannelId, Thumbnail, VideoItem};

/// YouTube playlist
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Playlist {
    /// Unique YouTube playlist ID
    pub id: String,
    /// Playlist name
    pub name: String,
    /// Playlist videos
    pub videos: Paginator<VideoItem>,
    /// Number of videos in the playlist
    pub video_count: u64,
    /// Playlist thumbnail
    pub thumbnail: Vec<Thumbnail>,
    /// Playlist description in rich text format
    pub description: Option<RichText>,
    /// Channel of the playlist
    pub channel: Option<ChannelId>,
    /// Last update date
    pub last_update: Option<Date>,
    /// Textual last update date
    pub last_update_txt: Option<String>,
    /// YouTube visitor data ID
    pub visitor_data: Option<String>,
}

util::debug_redacted!(
    Playlist,
    shown: [
        id, name, videos, video_count, thumbnail, description, channel, last_update,
        last_update_txt,
    ],
    secret: [visitor_data]
);
