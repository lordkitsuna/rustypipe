//! Video player data: streams, subtitles and DRM

use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::client::ClientType;
use crate::util::{self, Redacted};

use super::{Frameset, Thumbnail};

/// Video player data
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct VideoPlayer {
    /// Video metadata
    pub details: VideoPlayerDetails,
    /// List of streams containing both audio and video
    pub video_streams: Vec<VideoStream>,
    /// List of streams containing video only
    pub video_only_streams: Vec<VideoStream>,
    /// List of streams containing audio only
    pub audio_streams: Vec<AudioStream>,
    /// List of subtitles
    pub subtitles: Vec<Subtitle>,
    /// Lifetime of the stream URLs in seconds
    ///
    /// **Note:** use the `valid_until` value to check if the stream URLs are still valid,
    /// since it takes PO token lifetime into account.
    pub expires_in_seconds: u32,
    /// Date until which the stream URLs are valid
    #[serde(with = "time::serde::rfc3339")]
    pub valid_until: OffsetDateTime,
    /// HLS manifest URL (for livestreams)
    pub hls_manifest_url: Option<String>,
    /// Dash manifest URL (for livestreams)
    pub dash_manifest_url: Option<String>,
    /// Video frames for seek preview
    pub preview_frames: Vec<Frameset>,
    /// Video player DRM config
    ///
    /// [`None`] if the video is not DRM-protected
    pub drm: Option<VideoPlayerDrm>,
    /// Client type with which the player was fetched
    pub client_type: ClientType,
    /// YouTube visitor data ID
    pub visitor_data: Option<String>,
    /// Signed SABR (server-abr) playback endpoint, when the client received
    /// one.
    ///
    /// **Secret:** contains signed URL parameters. Never log it or embed it
    /// in an error message.
    #[serde(default)]
    pub server_abr_streaming_url: Option<String>,
    /// Base64url `videoPlaybackUstreamerConfig` blob, when the client
    /// received one. Echoed back by the SABR server.
    ///
    /// **Secret:** never log it or embed it in an error message.
    #[serde(default)]
    pub video_playback_ustreamer_config: Option<String>,
    /// The playback report URLs, when the answer had both.
    #[serde(default)]
    pub playback_tracking: Option<PlaybackTracking>,
    /// True if YouTube scheduled an ad for this playback.
    ///
    /// With the web clients, the SABR server then holds the video back for as long as the
    /// ad before it would play (4 to 24 seconds seen in December 2026).
    #[serde(default)]
    pub has_ad_slots: bool,
}

/// The report URLs a player sends while playing:
/// `playbackTracking.videostatsPlaybackUrl` and `videostatsWatchtimeUrl`.
///
/// **Secret:** both carry signed ids. Never log them or put them in an
/// error message.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaybackTracking {
    /// Sent once when playback starts (`/api/stats/playback`).
    pub playback_url: String,
    /// Sent while watching, with the played ranges (`/api/stats/watchtime`).
    pub watchtime_url: String,
    /// A fresh content playback nonce for this playback: the reports and
    /// the SABR session that plays it share it, as the page's do.
    pub cpn: String,
}

impl fmt::Debug for PlaybackTracking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlaybackTracking(<redacted>)")
    }
}

/// Video metadata from the player
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoPlayerDetails {
    /// Unique YouTube video ID
    pub id: String,
    /// Video title
    pub name: Option<String>,
    /// Video description in plaintext format
    pub description: Option<String>,
    /// Video duration in seconds
    ///
    /// Is zero for livestreams
    pub duration: u32,
    /// Video thumbnail
    pub thumbnail: Vec<Thumbnail>,
    /// Channel ID of the video
    pub channel_id: String,
    /// Channel name of the video
    pub channel_name: Option<String>,
    /// Number of views / current viewers in case of a livestream.
    pub view_count: Option<u64>,
    /// List of words that describe the topic of the video
    pub keywords: Vec<String>,
    /// True if the video is an active livestream
    pub is_live: bool,
    /// True if the video is/was livestreamed
    pub is_live_content: bool,
}

/// Video stream
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoStream {
    /// Video stream URL
    pub url: String,
    /// YouTube stream format identifier
    pub itag: u32,
    /// Stream bitrate (in bits/second)
    pub bitrate: u32,
    /// Average stream bitrate (in bits/second)
    pub average_bitrate: u32,
    /// Video file size in bytes
    pub size: Option<u64>,
    /// Index range (used for DASH streaming)
    ///
    /// As YouTube states it: `end` is the last byte, not the one after it.
    pub index_range: Option<Range<u32>>,
    /// Init range (used for DASH streaming)
    ///
    /// As YouTube states it: `end` is the last byte, not the one after it.
    pub init_range: Option<Range<u32>>,
    /// Video duration in milliseconds
    pub duration_ms: Option<u32>,
    /// Video width in pixels
    pub width: u32,
    /// Video height in pixels
    pub height: u32,
    /// Video frames per second
    pub fps: u8,
    /// Quality text (e.g. "1080p60")
    pub quality: String,
    /// True if the video is HDR
    pub hdr: bool,
    /// MIME file type
    pub mime: String,
    /// Video file format
    pub format: VideoFormat,
    /// Video codec
    pub codec: VideoCodec,
    /// DRM track type
    ///
    /// [`None`] if the track is not DRM-protected
    pub drm_track_type: Option<DrmTrackType>,
    /// List of DRM systems that can decrypt this track
    pub drm_systems: Vec<DrmSystem>,
    /// Format last-modified timestamp (decimal string, microsecond scale).
    /// Part of the SABR format identity.
    #[serde(default)]
    pub last_modified: Option<String>,
    /// Format tags such as `acont=original:lang=en-US`, or the same as base64
    /// protobuf. Taken from the stream URL query when the format object does not
    /// carry an `xtags` field.
    /// Part of the SABR format identity.
    #[serde(default)]
    pub xtags: Option<String>,
}

/// Audio stream
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct AudioStream {
    /// Audio stream URL
    pub url: String,
    /// YouTube stream format identifier
    pub itag: u32,
    /// Stream bitrate (in bits/second)
    pub bitrate: u32,
    /// Average stream bitrate (in bits/second)
    pub average_bitrate: u32,
    /// Audio file size in bytes, 0 if YouTube does not state it
    pub size: u64,
    /// Index range (used for DASH streaming)
    ///
    /// As YouTube states it: `end` is the last byte, not the one after it.
    pub index_range: Option<Range<u32>>,
    /// Init range (used for DASH streaming)
    ///
    /// As YouTube states it: `end` is the last byte, not the one after it.
    pub init_range: Option<Range<u32>>,
    /// Audio duration in milliseconds
    pub duration_ms: Option<u32>,
    /// MIME file type
    pub mime: String,
    /// Audio file format
    pub format: AudioFormat,
    /// Audio codec
    pub codec: AudioCodec,
    /// Number of audio channels
    pub channels: Option<u8>,
    /// Audio loudness for volume normalization
    ///
    /// The track volume correction factor (0-1) can be calculated using this formula
    ///
    /// `10^(-loudness_db/20)`
    ///
    /// Note that the `loudness_db` value is the inverse of the usual ReplayGain track gain
    /// parameter, i.e. a value of 6 means the volume should be reduced by 6dB and the
    /// track gain parameter would be -6.
    ///
    /// More information about ReplayGain and how to apply this infomation to audio files
    /// can be found here: <https://wiki.hydrogenaud.io/index.php?title=ReplayGain_1.0_specification>.
    ///
    /// The loudness parameter is not available when using the Android client.
    pub loudness_db: Option<f32>,
    /// Audio track information
    ///
    /// Videos can have multiple audio tracks (different languages).
    /// In this case, this object shows to which track the stream belongs to.
    ///
    /// This is None if the video contains only 1 audio track.
    pub track: Option<AudioTrack>,
    /// DRM track type
    ///
    /// [`None`] if the track is not DRM-protected
    pub drm_track_type: Option<DrmTrackType>,
    /// List of DRM systems that can decrypt this track
    pub drm_systems: Vec<DrmSystem>,
    /// Format last-modified timestamp (decimal string, microsecond scale).
    /// Part of the SABR format identity.
    #[serde(default)]
    pub last_modified: Option<String>,
    /// Format tags such as `acont=original:lang=en-US`, or the same as base64
    /// protobuf. Taken from the stream URL query when the format object does not
    /// carry an `xtags` field.
    /// Part of the SABR format identity.
    #[serde(default)]
    pub xtags: Option<String>,
}

/// Video player DRM parameters
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct VideoPlayerDrm {
    /// Widevine service certificate
    pub widevine_service_cert: Option<Vec<u8>>,
    /// DRM parameters for the license API
    pub drm_params: String,
    /// DRM session id parameter for the license API
    pub drm_session_id: String,
    /// List of track types available for playback
    pub authorized_track_types: Vec<DrmTrackType>,
}

/// Video player DRM parameters
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct DrmLicense {
    /// DRM license
    pub license: Vec<u8>,
    /// List of authorized formats with track type and 16-byte key ID
    pub authorized_formats: Vec<(DrmTrackType, [u8; 16])>,
}

/// Video codec
#[derive(
    Default, Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum VideoCodec {
    /// Unknown codec
    #[default]
    Unknown,
    /// MPEG-4 Part 14 <https://en.wikipedia.org/wiki/MPEG-4_Part_14>
    Mp4v,
    /// avc1 aka H.264: <https://en.wikipedia.org/wiki/Advanced_Video_Coding>
    Avc1,
    /// VP9: <https://en.wikipedia.org/wiki/VP9>
    Vp9,
    /// AV1, the latest codec: <https://en.wikipedia.org/wiki/AV1>
    Av01,
}

/// Audio codec
#[derive(
    Default, Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AudioCodec {
    /// Unknown codec
    #[default]
    Unknown,
    /// MP4A aka AAC: <https://en.wikipedia.org/wiki/Advanced_Audio_Coding>
    Mp4a,
    /// Opus: <https://en.wikipedia.org/wiki/Opus_(audio_format)>
    Opus,
    /// Dolby Digital / AC-3: <https://en.wikipedia.org/wiki/Dolby_Digital>
    #[serde(rename = "ac-3")]
    Ac3,
    /// Dolby Digital Plus / EC-3: <https://en.wikipedia.org/wiki/Dolby_Digital_Plus>
    #[serde(rename = "ec-3")]
    Ec3,
}

/// Video file type
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum VideoFormat {
    /// `*.3gp`
    #[serde(rename = "3gp")]
    ThreeGp,
    /// `*.mp4`
    Mp4,
    /// `*.webm`
    Webm,
}

/// DRM track type
///
/// Depending on the purchased video and the device's DRM capabilites, only a subset of track
/// types may be available for playback.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DrmTrackType {
    /// Audio track
    Audio,
    /// Standard definition video (max. 480p)
    Sd,
    /// High definition video (max. 1080p)
    Hd,
    /// Ultra high definition video (2160p)
    Uhd1,
}

/// DRM system used to protect tracks
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DrmSystem {
    /// Google Widevine
    ///
    /// <https://en.wikipedia.org/wiki/Widevine>
    Widevine,
    /// Microsoft PlayReady
    ///
    /// <https://en.wikipedia.org/wiki/PlayReady>
    Playready,
    /// Apple FairPlay
    ///
    /// <https://en.wikipedia.org/wiki/FairPlay>
    Fairplay,
}

impl DrmSystem {
    pub(crate) fn req_param(self) -> &'static str {
        match self {
            DrmSystem::Widevine => "DRM_SYSTEM_WIDEVINE",
            DrmSystem::Playready => "DRM_SYSTEM_PLAYREADY",
            DrmSystem::Fairplay => "DRM_SYSTEM_FAIRPLAY",
        }
    }
}

/// Audio track information
///
/// Videos can have multiple audio tracks (different languages).
/// In this case, this object shows to which track the stream belongs to.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioTrack {
    /// Track ID (e.g. `en.0`)
    pub id: String,
    /// Language code (e.g. `en-US`, `de`)
    pub lang: Option<String>,
    /// Language name (e.g. "English")
    pub lang_name: String,
    /// True if this is the default audio track chosen by YouTube
    ///
    /// Note that YouTube's selection depends on the client type used to fetch the player.
    /// Some players
    pub is_default: bool,
    /// Audio track type (e.g. *Original*, *Dubbed*)
    pub track_type: Option<AudioTrackType>,
}

impl AudioStream {
    /// Whether this is the "stable volume" variant: the same audio with a
    /// compressed dynamic range, which YouTube lists next to the normal one
    pub(crate) fn is_drc(&self) -> bool {
        self.xtags.as_deref().is_some_and(|xtags| {
            AudioTrack::tags(xtags)
                .iter()
                .any(|(key, value)| key == "drc" && value == "1")
        })
    }
}

impl AudioTrack {
    /// The key/value pairs of a format's `xtags`, empty if it has none
    ///
    /// Stream URLs have them as text (`acont=original:lang=en-US`), the format
    /// objects as base64 protobuf: repeated fields 1, each with a key (1) and a
    /// value (2).
    pub(crate) fn tags(xtags: &str) -> Vec<(String, String)> {
        // Base64 has `=` only at its end
        let unpadded = xtags.trim_end_matches('=');
        if unpadded.contains('=') {
            return xtags
                .split(':')
                .filter_map(|tag| tag.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect();
        }
        let Ok(message) = data_encoding::BASE64URL_NOPAD.decode(unpadded.as_bytes()) else {
            return Vec::new();
        };

        let mut tags = Vec::new();
        let mut rest = message.as_slice();
        // 0x0a: field 1 with a length, which is a single byte below 128
        while let [0x0a, len @ 0..=0x7f, following @ ..] = rest {
            let Some((entry, next)) = following.split_at_checked(usize::from(*len)) else {
                break;
            };
            let field = |number| util::string_from_pb(entry.iter().copied(), number);
            if let (Some(key), Some(value)) = (field(1), field(2)) {
                tags.push((key, value));
            }
            rest = next;
        }
        tags
    }
}

/// Audio file type
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AudioFormat {
    /// `*.m4a`
    M4a,
    /// `*.webm`
    Webm,
}

/// Audio track type
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AudioTrackType {
    /// An original audio track of the video
    Original,
    /// An audio track with the original voices replaced, typically in a different language
    Dubbed,
    /// An audio track dubbed using YouTube's AI powered AutoDub feature
    DubbedAuto,
    /// A descriptive audio track
    ///
    /// A descriptive audio track is an audio track in which descriptions of visual elements of
    /// a video are added to the original audio, with the goal to make a video more accessible to
    /// blind and visually impaired people.
    ///
    /// See <https://en.wikipedia.org/wiki/Audio_description>
    Descriptive,
}

/// YouTube provides subtitles in different formats.
///
/// srv1 (XML) is the default format, to request a different format you have
/// to append `&fmt=<Format>` to the URL.
///
/// # Subtitle formats
///
/// ### `srv1` (default)
///
/// ```xml
/// <?xml version="1.0" encoding="utf-8"?>
/// <transcript>
///     <text start="0.12" dur="1.59">- [Mr Beast] I built two massive circles</text>
///     <text start="1.71" dur="3.39">and put 100 boys in one
/// and 100 girls in the other</text>
/// </transcript>
/// ```
///
/// ### `srv2`
///
/// ```xml
/// <?xml version="1.0" encoding="utf-8"?>
/// <timedtext>
///   <text t="120" d="1590">- [Mr Beast] I built two massive circles</text>
///   <text t="1710" d="3390">and put 100 boys in one
/// and 100 girls in the other</text>
/// </timedtext>
/// ```
///
/// ### `srv3`
///
/// ```xml
/// <?xml version="1.0" encoding="utf-8"?>
/// <timedtext format="3">
///   <body>
///     <p t="120" d="1590">- [Mr Beast] I built two massive circles</p>
///     <p t="1710" d="3390">and put 100 boys in one
/// and 100 girls in the other</p>
///   </body>
/// </timedtext>
/// ```
///
/// ### `json3`
///
/// ```json
/// {
///   "wireMagic": "pb3",
///   "pens": [{}],
///   "wsWinStyles": [{}],
///   "wpWinPositions": [{}],
///   "events": [
///     {
///       "tStartMs": 120,
///       "dDurationMs": 1590,
///       "segs": [
///         {
///           "utf8": "- [Mr Beast] I built two massive circles"
///         }
///       ]
///     },
///     {
///       "tStartMs": 1710,
///       "dDurationMs": 3390,
///       "segs": [
///         {
///           "utf8": "and put 100 boys in one\nand 100 girls in the other"
///         }
///       ]
///     }
///   ]
/// }
/// ```
///
/// ### Timed Text Markup Language (`ttml`)
///
/// ```xml
/// <?xml version="1.0" encoding="utf-8" ?>
/// <tt xml:lang="en-US" xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:tts="http://www.w3.org/ns/ttml#styling" xmlns:ttp="http://www.w3.org/ns/ttml#parameter" ttp:profile="http://www.w3.org/TR/profile/sdp-us" >
/// <head>
/// <styling>
/// <style xml:id="s1" tts:textAlign="center" tts:extent="90% 90%" tts:origin="5% 5%" tts:displayAlign="after"/>
/// <style xml:id="s2" tts:fontSize=".72c" tts:backgroundColor="black" tts:color="white"/>
/// </styling>
/// <layout>
/// <region xml:id="r1" style="s1"/>
/// </layout>
/// </head>
/// <body region="r1">
/// <div>
/// <p begin="00:00:00.120" end="00:00:01.710" style="s2">- [Mr Beast] I built two massive circles</p>
/// <p begin="00:00:01.710" end="00:00:05.100" style="s2">and put 100 boys in one<br />and 100 girls in the other</p>
/// </div>
/// </body>
/// </tt>
/// ```
///
/// ### WebVTT (`vtt`)
///
/// ```txt
/// WEBVTT
/// Kind: captions
/// Language: en-US
///
/// 00:00:00.120 --> 00:00:01.710
/// - [Mr Beast] I built two massive circles
///
/// 00:00:01.710 --> 00:00:05.100
/// and put 100 boys in one
/// and 100 girls in the other
/// ```
///
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Subtitle {
    /// URL of the subtitle file
    pub url: String,
    /// Subtitle language code (e.g. "en")
    pub lang: String,
    /// Subtitle language name (e.g. "English")
    pub lang_name: String,
    /// True if the subtitle was automatically generated
    /// by YouTube's speech recognition
    pub auto_generated: bool,
}

// `Debug` output ends up in logs, so it leaves out the signed URLs, tokens and keys
impl fmt::Debug for VideoPlayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoPlayer")
            .field("details", &self.details)
            .field("video_streams", &self.video_streams)
            .field("video_only_streams", &self.video_only_streams)
            .field("audio_streams", &self.audio_streams)
            .field("subtitles", &self.subtitles)
            .field("expires_in_seconds", &self.expires_in_seconds)
            .field("valid_until", &self.valid_until)
            .field(
                "hls_manifest_url",
                &self.hls_manifest_url.as_ref().map(|_| Redacted),
            )
            .field(
                "dash_manifest_url",
                &self.dash_manifest_url.as_ref().map(|_| Redacted),
            )
            .field("preview_frames", &self.preview_frames)
            .field("drm", &self.drm)
            .field("client_type", &self.client_type)
            .field(
                "visitor_data",
                &self.visitor_data.as_ref().map(|_| Redacted),
            )
            .field(
                "server_abr_streaming_url",
                &self.server_abr_streaming_url.as_ref().map(|_| Redacted),
            )
            .field(
                "video_playback_ustreamer_config",
                &self
                    .video_playback_ustreamer_config
                    .as_ref()
                    .map(|_| Redacted),
            )
            .field("playback_tracking", &self.playback_tracking)
            .field("has_ad_slots", &self.has_ad_slots)
            .finish()
    }
}

impl fmt::Debug for VideoStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoStream")
            .field("url", &Redacted)
            .field("itag", &self.itag)
            .field("bitrate", &self.bitrate)
            .field("average_bitrate", &self.average_bitrate)
            .field("size", &self.size)
            .field("index_range", &self.index_range)
            .field("init_range", &self.init_range)
            .field("duration_ms", &self.duration_ms)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("fps", &self.fps)
            .field("quality", &self.quality)
            .field("hdr", &self.hdr)
            .field("mime", &self.mime)
            .field("format", &self.format)
            .field("codec", &self.codec)
            .field("drm_track_type", &self.drm_track_type)
            .field("drm_systems", &self.drm_systems)
            .field("last_modified", &self.last_modified)
            .field("xtags", &self.xtags)
            .finish()
    }
}

impl fmt::Debug for AudioStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioStream")
            .field("url", &Redacted)
            .field("itag", &self.itag)
            .field("bitrate", &self.bitrate)
            .field("average_bitrate", &self.average_bitrate)
            .field("size", &self.size)
            .field("index_range", &self.index_range)
            .field("init_range", &self.init_range)
            .field("duration_ms", &self.duration_ms)
            .field("mime", &self.mime)
            .field("format", &self.format)
            .field("codec", &self.codec)
            .field("channels", &self.channels)
            .field("loudness_db", &self.loudness_db)
            .field("track", &self.track)
            .field("drm_track_type", &self.drm_track_type)
            .field("drm_systems", &self.drm_systems)
            .field("last_modified", &self.last_modified)
            .field("xtags", &self.xtags)
            .finish()
    }
}

impl fmt::Debug for VideoPlayerDrm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoPlayerDrm")
            .field("widevine_service_cert", &self.widevine_service_cert)
            .field("drm_params", &Redacted)
            .field("drm_session_id", &Redacted)
            .field("authorized_track_types", &self.authorized_track_types)
            .finish()
    }
}

impl fmt::Debug for DrmLicense {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DrmLicense")
            .field("license", &Redacted)
            .field("authorized_formats", &self.authorized_formats)
            .finish()
    }
}

impl fmt::Debug for Subtitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subtitle")
            .field("url", &Redacted)
            .field("lang", &self.lang)
            .field("lang_name", &self.lang_name)
            .field("auto_generated", &self.auto_generated)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufReader;

    use path_macro::path;
    use rstest::rstest;

    use super::*;
    use crate::util::tests::TESTFILES;

    #[rstest]
    #[case::text("acont=dubbed:lang=de-DE", &[("acont", "dubbed"), ("lang", "de-DE")])]
    #[case::protobuf(
        "ChEKBWFjb250EghvcmlnaW5hbAoICgNkcmMSATEKDQoEbGFuZxIFZW4tVVM",
        &[("acont", "original"), ("drc", "1"), ("lang", "en-US")]
    )]
    #[case::padded(
        "ChEKBWFjb250EghvcmlnaW5hbAoNCgRsYW5nEgVlbi1VUw==",
        &[("acont", "original"), ("lang", "en-US")]
    )]
    #[case::empty("", &[])]
    #[case::not_base64("!!", &[])]
    #[case::too_long("Cn8B", &[])]
    fn format_tags(#[case] xtags: &str, #[case] expected: &[(&str, &str)]) {
        let tags = AudioTrack::tags(xtags);
        let tags: Vec<_> = tags.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(tags, expected);
    }

    #[rstest]
    #[case::hdr("hdr")]
    #[case::drm("drm")]
    fn debug_hides_secrets(#[case] name: &str) {
        let json_path = path!(*TESTFILES / "player_model" / format!("{name}.json"));
        let json_file = File::open(json_path).unwrap();
        let mut player: VideoPlayer = serde_json::from_reader(BufReader::new(json_file)).unwrap();
        player.preview_frames.clear();
        player.server_abr_streaming_url = Some("https://example.com/sabr?sig=secret".to_owned());
        player.video_playback_ustreamer_config = Some("secret".to_owned());
        player.visitor_data = Some("secret".to_owned());

        let debug = format!("{player:?}");
        assert!(!debug.contains("videoplayback"), "stream URL in {debug}");
        assert!(!debug.contains("timedtext"), "subtitle URL in {debug}");
        assert!(!debug.contains("secret"), "secret in {debug}");
        assert!(
            debug.contains("url: <redacted>"),
            "no redacted URL in {debug}"
        );
        if let Some(drm) = &player.drm {
            assert!(!debug.contains(&drm.drm_params), "drm_params in {debug}");
            assert!(
                !debug.contains(&drm.drm_session_id),
                "drm_session_id in {debug}"
            );
        }
    }
}
