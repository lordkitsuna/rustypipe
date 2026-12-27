//! What to download: the video's metadata and the container format

use rustypipe::model::traits::YtEntity;
use rustypipe::model::TrackItem;

/// Video to be downloaded
#[derive(Default)]
pub struct DownloadVideo {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) channel_id: Option<String>,
    pub(crate) channel_name: Option<String>,
    pub(crate) album_id: Option<String>,
    pub(crate) album_name: Option<String>,
    pub(crate) track_nr: Option<u16>,
}

impl DownloadVideo {
    /// Get the YouTube video id
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Create a new DownloadVideo from a YouTube entity
    pub fn from_entity(video: &impl YtEntity) -> Self {
        DownloadVideo {
            id: video.id().to_owned(),
            name: Some(video.name().to_owned()),
            channel_id: video.channel_id().map(str::to_owned),
            channel_name: video
                .channel_name()
                .map(|n| n.strip_suffix("- Topic").unwrap_or(n).trim().to_owned()),
            album_id: None,
            album_name: None,
            track_nr: None,
        }
    }

    /// Create a new DownloadVideo from a YTM track
    pub fn from_track(track: &TrackItem) -> Self {
        DownloadVideo {
            id: track.id.to_owned(),
            name: Some(track.name.to_owned()),
            channel_id: track.channel_id().map(str::to_owned),
            channel_name: track.channel_name().map(str::to_owned),
            album_id: track.album.as_ref().map(|b| b.id.to_owned()),
            album_name: track.album.as_ref().map(|b| b.name.to_owned()),
            track_nr: track.track_nr,
        }
    }
}

/// Video container format for downloading
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub enum DownloadVideoFormat {
    /// .mp4
    #[default]
    Mp4,
    /// .mkv
    Mkv,
    /// .webm
    Webm,
}

impl DownloadVideoFormat {
    /// Get the video format file extension
    pub fn extension(&self) -> &'static str {
        match self {
            DownloadVideoFormat::Mp4 => "mp4",
            DownloadVideoFormat::Mkv => "mkv",
            DownloadVideoFormat::Webm => "webm",
        }
    }

    /// Get the video format from the given file extension
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext {
            "mp4" => Some(Self::Mp4),
            "mkv" => Some(Self::Mkv),
            "webm" => Some(Self::Webm),
            _ => None,
        }
    }
}
