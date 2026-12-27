//! Mapping the streams of a player answer: formats, codecs and usable URLs

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use regex::Regex;
use url::Url;

use crate::deobfuscate::{DeobfData, Deobfuscator};
use crate::error::internal::DeobfError;
use crate::error::ExtractionError;
use crate::model::traits::QualityOrd;
use crate::model::{
    AudioCodec, AudioFormat, AudioStream, AudioTrack, VideoCodec, VideoFormat, VideoStream,
};
use crate::util;

use super::response::player::{self, Format, Secret};
use super::MapResult;

/// Longest run of the solver for all streams of one answer (normally some
/// milliseconds). Mapping runs on the async threads, and the solver's own limit is
/// for one value: an answer can have thousands of them.
const SOLVER_TIME_LIMIT: Duration = Duration::from_secs(10);

pub(super) struct StreamsMapper<'a> {
    deobf: Option<Arc<Deobfuscator>>,
    session_po_token: Option<&'a str>,
    streams: Streams,
    warnings: Vec<String>,
    /// First stream mapping error
    first_err: Option<ExtractionError>,
    /// Last obfuscated nsig parameter (cache)
    last_nsig: String,
    /// Last deobfuscated nsig parameter
    last_nsig_deobf: String,
    /// What is left of [`SOLVER_TIME_LIMIT`]
    solver_time_left: Duration,
    /// The response streams over SABR only: a format without `url` and
    /// `signatureCipher` maps with an empty URL instead of failing
    pub(super) sabr_only: bool,
}

#[derive(Default)]
pub(super) struct Streams {
    pub(super) video_streams: Vec<VideoStream>,
    pub(super) video_only_streams: Vec<VideoStream>,
    pub(super) audio_streams: Vec<AudioStream>,
}

impl<'a> StreamsMapper<'a> {
    pub(super) fn new(
        deobf_data: Option<&DeobfData>,
        session_po_token: Option<&'a str>,
    ) -> Result<Self, DeobfError> {
        let deobf = match deobf_data {
            Some(deobf_data) => Some(Deobfuscator::shared(deobf_data)?),
            None => None,
        };

        Ok(Self {
            deobf,
            session_po_token,
            streams: Streams::default(),
            warnings: Vec::new(),
            first_err: None,
            last_nsig: String::new(),
            last_nsig_deobf: String::new(),
            solver_time_left: SOLVER_TIME_LIMIT,
            sabr_only: false,
        })
    }

    pub(super) fn map_streams(&mut self, mut streams: MapResult<Vec<Format>>) {
        if !streams.warnings.is_empty() && self.first_err.is_none() {
            self.first_err = Some(ExtractionError::InvalidData(
                "could not read the stream formats".into(),
            ));
        }
        self.warnings.append(&mut streams.warnings);

        let map_e = |m: &mut Self, e: ExtractionError| {
            m.warnings.push(e.to_string());
            if m.first_err.is_none() {
                m.first_err = Some(e);
            }
        };

        for f in streams.c {
            if f.format_type == player::FormatType::FormatStreamTypeOtf {
                continue;
            }

            match (f.is_video(), f.is_audio()) {
                (true, true) => match self.map_video_stream(f) {
                    Ok(c) => self.streams.video_streams.push(c),
                    Err(e) => map_e(self, e),
                },
                (true, false) => match self.map_video_stream(f) {
                    Ok(c) => self.streams.video_only_streams.push(c),
                    Err(e) => map_e(self, e),
                },
                (false, true) => match self.map_audio_stream(f) {
                    Ok(c) => self.streams.audio_streams.push(c),
                    Err(e) => map_e(self, e),
                },
                (false, false) => map_e(
                    self,
                    ExtractionError::InvalidData(format!("invalid stream: itag {}", f.itag).into()),
                ),
            }
        }
    }

    pub(super) fn output(mut self) -> Result<MapResult<Streams>, ExtractionError> {
        // If we did not extract any streams and there were mapping errors, fail with the first error
        if self.streams.video_streams.is_empty()
            && (self.streams.video_only_streams.is_empty() || self.streams.audio_streams.is_empty())
        {
            if let Some(e) = self.first_err {
                return Err(e);
            }
        }

        self.streams.video_streams.sort_by(QualityOrd::quality_cmp);
        self.streams
            .video_only_streams
            .sort_by(QualityOrd::quality_cmp);
        self.streams.audio_streams.sort_by(QualityOrd::quality_cmp);

        Ok(MapResult {
            c: self.streams,
            warnings: self.warnings,
        })
    }

    pub(super) fn deobf(&self) -> Result<&Deobfuscator, DeobfError> {
        self.deobf
            .as_deref()
            .ok_or(DeobfError::Other("no deobfuscator".into()))
    }

    /// Run one transform of the solver, unless this answer has used up its time
    fn solve(
        &mut self,
        transform: impl FnOnce(&Deobfuscator) -> Result<String, DeobfError>,
    ) -> Result<String, DeobfError> {
        if self.solver_time_left.is_zero() {
            return Err(DeobfError::Other(
                "the streams take too long to solve".into(),
            ));
        }
        let start = Instant::now();
        let res = transform(self.deobf()?);
        self.solver_time_left = self.solver_time_left.saturating_sub(start.elapsed());
        res
    }

    pub(super) fn cipher_to_url_params(
        &mut self,
        signature_cipher: &str,
    ) -> Result<(Url, BTreeMap<String, String>), DeobfError> {
        let params: HashMap<Cow<str>, Cow<str>> =
            url::form_urlencoded::parse(signature_cipher.as_bytes()).collect();

        // Parameters:
        // `s`: Obfuscated signature
        // `sp`: Signature parameter
        // `url`: URL that is missing the signature parameter

        let sig = params.get("s").ok_or(DeobfError::Extraction("s param"))?;
        let sp = params.get("sp").ok_or(DeobfError::Extraction("sp param"))?;
        let raw_url = params
            .get("url")
            .ok_or(DeobfError::Extraction("no url param"))?;
        let (url_base, mut url_params) =
            util::url_to_params(raw_url).or(Err(DeobfError::Extraction("url params")))?;

        let deobf_sig = self.solve(|deobf| deobf.deobfuscate_sig(sig))?;
        url_params.insert(sp.to_string(), deobf_sig);

        Ok((url_base, url_params))
    }

    /// Apply the `n` transform to the `serverAbrStreamingUrl`. Without
    /// deobfuscation data (IOS/TV) the URL is unchanged.
    pub(super) fn map_sabr_url(&mut self, url: String) -> Result<String, DeobfError> {
        let (url_base, mut url_params) =
            util::url_to_params(&url).or(Err(DeobfError::Extraction("sabr url params")))?;
        if !is_https(&url_base) {
            return Err(DeobfError::Extraction("https sabr url"));
        }
        if self.deobf.is_none() || !url_params.contains_key("n") {
            return Ok(url);
        }
        self.deobf_nsig(&mut url_params)?;
        Url::parse_with_params(url_base.as_str(), url_params.iter())
            .map(|url| url.to_string())
            .map_err(|_| DeobfError::Other("could not combine the SABR url".into()))
    }

    pub(super) fn deobf_nsig(
        &mut self,
        url_params: &mut BTreeMap<String, String>,
    ) -> Result<(), DeobfError> {
        if let Some(n) = url_params.get("n") {
            let nsig = if n == &self.last_nsig {
                self.last_nsig_deobf.to_owned()
            } else {
                let nsig = self.solve(|deobf| deobf.deobfuscate_nsig(n))?;
                self.last_nsig.clone_from(n);
                self.last_nsig_deobf.clone_from(&nsig);
                nsig
            };

            url_params.insert("n".to_owned(), nsig);
        };
        Ok(())
    }

    /// The errors name no part of the URL or cipher: they end up in logs and
    /// warnings.
    pub(super) fn map_url(
        &mut self,
        url: Option<&str>,
        signature_cipher: Option<&str>,
    ) -> Result<UrlMapRes, ExtractionError> {
        let (url_base, mut url_params) = match url {
            Some(url) => util::url_to_params(url)
                .map_err(|_| ExtractionError::InvalidData("could not parse stream url".into())),
            None => match signature_cipher {
                Some(signature_cipher) => {
                    self.cipher_to_url_params(signature_cipher).map_err(|e| {
                        ExtractionError::InvalidData(
                            format!("could not deobfuscate signatureCipher: {e}").into(),
                        )
                    })
                }
                None if self.sabr_only => {
                    return Ok(UrlMapRes {
                        url: String::new(),
                        xtags: None,
                    })
                }
                None => Err(ExtractionError::InvalidData(
                    "stream contained neither url or cipher".into(),
                )),
            },
        }?;

        if !is_https(&url_base) {
            return Err(ExtractionError::InvalidData(
                "stream url is not https".into(),
            ));
        }
        self.deobf_nsig(&mut url_params)?;
        if let Some(pot) = self
            .session_po_token
            .filter(|_| is_youtube_stream_host(&url_base))
        {
            url_params.insert("pot".to_owned(), pot.to_owned());
        }

        let url = Url::parse_with_params(url_base.as_str(), url_params.iter())
            .map_err(|_| ExtractionError::InvalidData("could not combine URL".into()))?;

        Ok(UrlMapRes {
            url: url.to_string(),
            xtags: url_params.get("xtags").cloned(),
        })
    }

    pub(super) fn map_video_stream(
        &mut self,
        f: player::Format,
    ) -> Result<VideoStream, ExtractionError> {
        let Some((mtype, codecs)) = parse_mime(&f.mime_type) else {
            return Err(ExtractionError::InvalidData(
                format!(
                    "invalid mime type `{}` in video format. itag: {}",
                    f.mime_type, f.itag
                )
                .into(),
            ));
        };
        let Some(format) = get_video_format(mtype) else {
            return Err(ExtractionError::InvalidData(
                format!("invalid video format. itag: {}", f.itag).into(),
            ));
        };
        let map_res = self.map_url(
            f.url.as_ref().map(Secret::as_str),
            f.signature_cipher.as_ref().map(Secret::as_str),
        )?;
        // `Format::is_video` is only true if all of them are there
        let (Some(width), Some(height), Some(fps), Some(quality)) =
            (f.width, f.height, f.fps, f.quality_label)
        else {
            return Err(ExtractionError::InvalidData(
                format!(
                    "video format without size, fps or quality. itag: {}",
                    f.itag
                )
                .into(),
            ));
        };

        Ok(VideoStream {
            url: map_res.url,
            itag: f.itag,
            bitrate: f.bitrate,
            average_bitrate: f.average_bitrate.unwrap_or(f.bitrate),
            size: f.content_length,
            index_range: f.index_range,
            init_range: f.init_range,
            duration_ms: f.approx_duration_ms,
            width,
            height,
            fps,
            quality,
            hdr: f.color_info.unwrap_or_default().primaries
                == player::Primaries::ColorPrimariesBt2020,
            format,
            codec: get_video_codec(codecs),
            mime: f.mime_type,
            drm_track_type: f.drm_track_type.map(|t| t.into()),
            drm_systems: f.drm_families.into_iter().map(|t| t.into()).collect(),
            last_modified: f.last_modified,
            // the format object carries `xtags` only on some clients; the URL
            // query parameter is the fallback rustypipe already decoded
            xtags: f.xtags.or(map_res.xtags),
        })
    }

    pub(super) fn map_audio_stream(
        &mut self,
        f: player::Format,
    ) -> Result<AudioStream, ExtractionError> {
        let Some((mtype, codecs)) = parse_mime(&f.mime_type) else {
            return Err(ExtractionError::InvalidData(
                format!(
                    "invalid mime type `{}` in audio format. itag: {}",
                    f.mime_type, f.itag
                )
                .into(),
            ));
        };
        let format = get_audio_format(mtype).ok_or_else(|| {
            ExtractionError::InvalidData(format!("invalid audio format. itag: {}", f.itag).into())
        })?;
        let map_res = self.map_url(
            f.url.as_ref().map(Secret::as_str),
            f.signature_cipher.as_ref().map(Secret::as_str),
        )?;
        // Some videos (seen 2026-12-21 on an hour-long
        // one, every client) carry audio formats without `contentLength`.
        // Failing here made the whole video unplayable; the size is only
        // informational (players read the index range), so it is 0.
        let size = f.content_length.unwrap_or_else(|| {
            self.warnings
                .push(format!("no audio content length. itag: {}", f.itag));
            0
        });
        // The format object has the tags also if it has no URL (SABR); the URL's
        // are the fallback for clients that leave them out of the object
        let xtags = f.xtags.or(map_res.xtags);

        Ok(AudioStream {
            url: map_res.url,
            itag: f.itag,
            bitrate: f.bitrate,
            average_bitrate: f.average_bitrate.unwrap_or(f.bitrate),
            size,
            index_range: f.index_range,
            init_range: f.init_range,
            duration_ms: f.approx_duration_ms,
            format,
            codec: get_audio_codec(codecs),
            mime: f.mime_type,
            channels: f.audio_channels,
            loudness_db: f.loudness_db,
            track: f
                .audio_track
                .map(|t| self.map_audio_track(t, xtags.as_deref())),
            drm_track_type: f.drm_track_type.map(|t| t.into()),
            drm_systems: f.drm_families.into_iter().map(|t| t.into()).collect(),
            last_modified: f.last_modified,
            xtags,
        })
    }

    pub(super) fn map_audio_track(
        &mut self,
        track: player::AudioTrack,
        xtags: Option<&str>,
    ) -> AudioTrack {
        let mut lang = None;
        let mut track_type = None;

        for (key, value) in xtags.map(AudioTrack::tags).unwrap_or_default() {
            match key.as_str() {
                "lang" => lang = Some(value),
                "acont" => match serde_plain::from_str(&value) {
                    Ok(value) => track_type = Some(value),
                    Err(_) => self
                        .warnings
                        .push(format!("could not parse audio track type `{value}`")),
                },
                _ => {}
            }
        }

        AudioTrack {
            id: track.id,
            lang,
            lang_name: track.display_name,
            is_default: track.audio_is_default,
            track_type,
        }
    }
}

pub(super) struct UrlMapRes {
    pub(super) url: String,
    xtags: Option<String>,
}

/// Callers fetch the URLs of an answer. YouTube's are all https; another scheme would
/// send a signed URL unencrypted or reach a plain service of the caller's network.
fn is_https(url: &Url) -> bool {
    url.scheme() == "https"
}

/// Whether the PO token may be sent to the host of `url`: it is bound to a login or a
/// visitor and only meant for YouTube's servers.
fn is_youtube_stream_host(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        ["googlevideo.com", "youtube.com"].iter().any(|domain| {
            host.strip_suffix(domain)
                .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
        })
    })
}

fn parse_mime(mime: &str) -> Option<(&str, Vec<&str>)> {
    static PATTERN: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"(\w+/\w+);\scodecs="([a-zA-Z-0-9.,\s]*)""#)
            .expect("the MIME type pattern is a valid regex")
    });

    let captures = PATTERN.captures(mime)?;
    Some((
        captures.get(1)?.as_str(),
        captures.get(2)?.as_str().split(", ").collect(),
    ))
}

fn get_video_format(mtype: &str) -> Option<VideoFormat> {
    match mtype {
        "video/3gpp" => Some(VideoFormat::ThreeGp),
        "video/mp4" => Some(VideoFormat::Mp4),
        "video/webm" => Some(VideoFormat::Webm),
        _ => None,
    }
}

fn get_video_codec(codecs: Vec<&str>) -> VideoCodec {
    for codec in codecs {
        if codec.starts_with("avc1") {
            return VideoCodec::Avc1;
        } else if codec.starts_with("vp9") || codec.starts_with("vp09") {
            return VideoCodec::Vp9;
        } else if codec.starts_with("av01") {
            return VideoCodec::Av01;
        } else if codec.starts_with("mp4v") {
            return VideoCodec::Mp4v;
        }
    }
    VideoCodec::Unknown
}

fn get_audio_format(mtype: &str) -> Option<AudioFormat> {
    match mtype {
        "audio/mp4" => Some(AudioFormat::M4a),
        "audio/webm" => Some(AudioFormat::Webm),
        _ => None,
    }
}

fn get_audio_codec(codecs: Vec<&str>) -> AudioCodec {
    for codec in codecs {
        if codec.starts_with("mp4a") {
            return AudioCodec::Mp4a;
        } else if codec.starts_with("opus") {
            return AudioCodec::Opus;
        } else if codec.starts_with("ac-3") {
            return AudioCodec::Ac3;
        } else if codec.starts_with("ec-3") {
            return AudioCodec::Ec3;
        }
    }
    AudioCodec::Unknown
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;
    use crate::model::AudioTrackType;

    /// Without the type, `StreamFilter` cannot tell a dub from the original
    #[test]
    fn audio_tracks_without_a_url_have_language_and_type() {
        let format: Format = serde_json::from_value(serde_json::json!({
            "itag": 251,
            "mimeType": "audio/webm; codecs=\"opus\"",
            "bitrate": 140_000,
            "contentLength": "1000",
            "audioQuality": "AUDIO_QUALITY_MEDIUM",
            "audioSampleRate": "48000",
            "audioTrack": {"id": "ta.10", "displayName": "Tamil", "audioIsDefault": false},
            "xtags": "ChQKBWFjb250EgtkdWJiZWQtYXV0bwoKCgRsYW5nEgJ0YQ",
        }))
        .unwrap();
        let mut mapper = StreamsMapper::new(None, None).unwrap();
        mapper.sabr_only = true;

        let track = mapper.map_audio_stream(format).unwrap().track.unwrap();
        assert_eq!(track.lang.as_deref(), Some("ta"));
        assert_eq!(track.track_type, Some(AudioTrackType::DubbedAuto));
        assert!(mapper.warnings.is_empty(), "{:?}", mapper.warnings);
    }

    /// Otherwise it looks like a video without any streams
    #[rstest]
    #[case::unreadable(serde_json::json!([{"itag": "x"}]))]
    #[case::neither_audio_nor_video(serde_json::json!([
        {"itag": 1, "mimeType": "video/mp4; codecs=\"avc1.42001E\"", "bitrate": 1}
    ]))]
    fn answers_without_a_usable_stream_are_errors(#[case] formats: serde_json::Value) {
        let mut mapper = StreamsMapper::new(None, None).unwrap();
        mapper.map_streams(serde_json::from_value(formats).unwrap());
        assert!(mapper.output().is_err());
    }

    /// A new quality name changed a stream with audio into a video-only one, or
    /// removed the stream
    #[test]
    fn unknown_qualities_do_not_change_the_kind_of_stream() {
        let formats: MapResult<Vec<Format>> = serde_json::from_value(serde_json::json!([
            {
                "itag": 1, "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                "bitrate": 1000, "width": 640, "height": 360, "fps": 30,
                "quality": "medium", "qualityLabel": "360p",
                "audioQuality": "AUDIO_QUALITY_NEW", "audioSampleRate": "44100",
                "colorInfo": {"primaries": "COLOR_PRIMARIES_NEW"},
            },
            {
                "itag": 2, "mimeType": "video/mp4; codecs=\"av01.0.09M.08\"",
                "bitrate": 1000, "width": 5120, "height": 2880, "fps": 30,
                "quality": "new", "qualityLabel": "2880p",
            },
        ]))
        .unwrap();
        let mut mapper = StreamsMapper::new(None, None).unwrap();
        mapper.sabr_only = true;
        mapper.map_streams(formats);

        assert!(mapper.warnings.is_empty(), "{:?}", mapper.warnings);
        assert_eq!(mapper.streams.video_streams.len(), 1);
        assert_eq!(mapper.streams.video_only_streams.len(), 1);
        assert!(!mapper.streams.video_streams[0].hdr);
    }

    #[rstest]
    #[case::stream("https://rr1.googlevideo.com/videoplayback", true)]
    #[case::other_host("https://media.example/videoplayback", false)]
    #[case::look_alike("https://notgooglevideo.com/videoplayback", false)]
    #[case::as_subdomain("https://googlevideo.com.example/videoplayback", false)]
    #[case::as_user("https://googlevideo.com@media.example/videoplayback", false)]
    fn po_token_is_only_for_youtube_hosts(#[case] url: &str, #[case] expected: bool) {
        let mut mapper = StreamsMapper::new(None, Some("FAKE-TOKEN")).unwrap();
        // Without the `n` parameter no solver is needed
        let mapped = mapper.map_url(Some(url), None).unwrap().url;
        assert_eq!(mapped.contains("FAKE-TOKEN"), expected, "{mapped}");
    }

    #[rstest]
    #[case::http("http://127.0.0.1:8080/admin?a=b")]
    #[case::file("file:///etc/hostname")]
    fn urls_that_are_not_https_are_refused(#[case] url: &str) {
        let mut mapper = StreamsMapper::new(None, None).unwrap();
        assert!(mapper.map_url(Some(url), None).is_err(), "stream {url}");
        assert!(mapper.map_sabr_url(url.to_owned()).is_err(), "SABR {url}");
    }

    #[test]
    fn one_answer_cannot_keep_the_solver_busy() {
        // Every `n` value takes 20 ms
        let deobf_data = DeobfData {
            sig_fn: "var deobf_nsig=function(a){var end=Date.now()+20;\
                     while(Date.now()<end){}return 'x'+a.slice(1)};"
                .to_owned(),
            ..DeobfData::default()
        };
        let mut mapper = StreamsMapper::new(Some(&deobf_data), None).unwrap();
        mapper.solver_time_left = Duration::from_millis(10);

        let url = "https://rr1.googlevideo.com/videoplayback?n=";
        let first = mapper.map_url(Some(&format!("{url}abc")), None).unwrap();
        assert_eq!(first.url, format!("{url}xbc"));
        assert!(
            mapper.map_url(Some(&format!("{url}def")), None).is_err(),
            "the time of this answer is used up"
        );
        assert!(
            mapper.map_url(Some(&format!("{url}abc")), None).is_ok(),
            "a solved value needs no more time"
        );
    }
}
