//! YouTube API response models

mod channel;
mod convert;
mod frameset;
mod item;
mod music;
mod ordering;
mod player;
mod playlist;
mod thumbnail;
mod url_target;
mod video_details;

pub mod paginator;
pub mod richtext;
pub mod traits;

pub use channel::{
    Channel, ChannelId, ChannelInfo, ChannelRss, ChannelRssVideo, ChannelTag, Verification,
};
pub use frameset::{Frameset, FramesetUrls};
pub use item::{
    ChannelItem, HistoryItem, PlaylistItem, SearchResult, VideoId, VideoItem, WatchLink,
    YouTubeItem,
};
pub use music::{
    AlbumId, AlbumItem, AlbumType, ArtistId, ArtistItem, Lyrics, MusicAlbum, MusicArtist,
    MusicCharts, MusicGenre, MusicGenreItem, MusicGenreSection, MusicItem, MusicItemType,
    MusicPlaylist, MusicPlaylistItem, MusicRelated, MusicSearchResult, MusicSearchSuggestion,
    TrackDetails, TrackItem, TrackType, UserItem,
};
pub use player::{
    AudioCodec, AudioFormat, AudioStream, AudioTrack, AudioTrackType, DrmLicense, DrmSystem,
    DrmTrackType, PlaybackTracking, Subtitle, VideoCodec, VideoFormat, VideoPlayer,
    VideoPlayerDetails, VideoPlayerDrm, VideoStream,
};
pub use playlist::Playlist;
pub use thumbnail::Thumbnail;
pub use url_target::UrlTarget;
pub use video_details::{Chapter, Comment, VideoDetails};
