//! Metadata and cover images of audio files

use std::io::Cursor;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use lofty::config::WriteOptions;
use lofty::picture::{Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::{header, Response};
use rustypipe::model::richtext::ToPlaintext;
use rustypipe::model::{TrackItem, VideoDetails, VideoPlayerDetails};
use time::{Date, OffsetDateTime};
use tokio::task;

use crate::error::{DownloadError, Result};
use crate::query::DownloadQuery;
use crate::util;

/// Largest accepted cover image in bytes
const COVER_SIZE_LIMIT: usize = 20 * 1024 * 1024;
/// Limit for one cover image request
const COVER_TIMEOUT: Duration = Duration::from_secs(20);

const YMD_FORMAT: &[time::format_description::FormatItem] =
    time::macros::format_description!("[year]-[month]-[day]");

impl DownloadQuery {
    /// Fetch the metadata of a track and write it to its audio file
    pub(crate) async fn tag_audio_file(
        &self,
        file: &Path,
        details: Option<VideoDetails>,
        player_details: &VideoPlayerDetails,
        track_nr: Option<u16>,
    ) -> Result<()> {
        let q = self.dl.i.rp.query();
        let (details, track) = match details {
            Some(d) => (d, q.music_details(&self.video.id).await?),
            None => tokio::try_join!(
                q.video_details(&self.video.id),
                q.music_details(&self.video.id)
            )?,
        };
        let track = track.track;
        let cover = self.fetch_cover(&track, player_details).await?;

        let file = file.to_owned();
        let crop_cover = self.dl.i.crop_cover;
        // Decoding and cropping the cover would block the async runtime
        task::spawn_blocking(move || write_tags(&file, details, track, track_nr, cover, crop_cover))
            .await
            .map_err(|e| DownloadError::AudioTag(format!("tagging task: {e}").into()))?
    }

    async fn fetch_cover(
        &self,
        track: &TrackItem,
        player_details: &VideoPlayerDetails,
    ) -> Result<Option<Cover>> {
        // For YTM tracks the music details contain a high quality, square cover image, but for music videos
        // the cover images are cropped and of worse resolution.
        // Therefore we switch to the thumbnails from the player data if the music details contain no square
        // thumbnails.
        let thumbnail_music = track.cover.iter().max_by_key(|c| c.height);
        let thumbnail = thumbnail_music
            .filter(|tn| tn.height == tn.width)
            .or_else(|| player_details.thumbnail.iter().max_by_key(|c| c.height))
            .or(thumbnail_music);
        let Some(thumbnail) = thumbnail else {
            tracing::warn!("[{}]: no cover image found", self.video.id);
            return Ok(None);
        };
        let is_square = thumbnail.height == thumbnail.width;

        // Attempt to get the higher resolution, uncropped maxresdefault.jpg thumbnail if available
        let mut resp = None;
        if !is_square {
            let url = format!("https://i.ytimg.com/vi/{}/maxresdefault.jpg", track.id);
            resp = self.request_image(&url).await?.error_for_status().ok();
        }
        let resp = match resp {
            Some(resp) => resp,
            None => self
                .request_image(&thumbnail.url)
                .await?
                .error_for_status()?,
        };

        let format = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|fmt| fmt.to_str().ok())
            .and_then(ImageFormat::from_mime_type);
        Ok(Some(Cover {
            data: read_limited(resp, COVER_SIZE_LIMIT).await?,
            format,
            is_square,
        }))
    }

    async fn request_image(&self, url: &str) -> Result<Response> {
        let resp = self
            .dl
            .i
            .http
            .get(util::parse_public_url(url)?)
            .timeout(COVER_TIMEOUT)
            .send()
            .await?;
        Ok(resp)
    }
}

/// Cover image as sent by the server
struct Cover {
    data: Vec<u8>,
    format: Option<ImageFormat>,
    is_square: bool,
}

impl Cover {
    /// Crop the image to a square
    fn crop(self) -> Result<Self> {
        let img = match self.format {
            Some(format) => image::load_from_memory_with_format(&self.data, format)?,
            None => image::load_from_memory(&self.data)?,
        };

        let crop = smartcrop::find_best_crop_no_borders(&img, NonZeroU32::MIN, NonZeroU32::MIN)
            .map_err(|e| DownloadError::AudioTag(format!("image crop: {e}").into()))?
            .crop;
        let img = img.crop_imm(crop.x, crop.y, crop.width, crop.height);
        let mut data = Vec::new();
        img.write_with_encoder(JpegEncoder::new_with_quality(&mut data, 90))?;
        Ok(Self {
            data,
            format: Some(ImageFormat::Jpeg),
            is_square: true,
        })
    }
}

/// Read the body of an answer, an error if it is longer than `limit` bytes
async fn read_limited(resp: Response, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if chunk.len() > limit.saturating_sub(data.len()) {
            return Err(DownloadError::AudioTag(
                format!("cover image is larger than {limit} bytes").into(),
            ));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn write_tags(
    file: &Path,
    details: VideoDetails,
    track: TrackItem,
    track_nr: Option<u16>,
    cover: Option<Cover>,
    crop_cover: bool,
) -> Result<()> {
    let mut tagged_file = lofty::read_from_path(file)?;
    let tag = match tagged_file.primary_tag_mut() {
        Some(primary_tag) => primary_tag,
        None => {
            if let Some(first_tag) = tagged_file.first_tag_mut() {
                first_tag
            } else {
                let tag_type = tagged_file.primary_tag_type();
                tagged_file.insert_tag(Tag::new(tag_type));

                tagged_file
                    .primary_tag_mut()
                    .expect("a file accepts a tag of its own primary type")
            }
        }
    };

    let description = details.description.to_plaintext();

    tag.set_album(
        track
            .album
            .map(|b| b.name)
            .unwrap_or_else(|| track.name.clone()),
    );
    tag.set_artist(
        track
            .artists
            .into_iter()
            .next()
            .map(|a| a.name)
            .unwrap_or(details.channel.name),
    );
    tag.set_title(track.name);
    if let Some(release_date) = extract_yt_release_date(&description, details.publish_date) {
        if let Ok(date_str) = release_date.format(&YMD_FORMAT) {
            tag.insert_text(ItemKey::RecordingDate, date_str);
        }
    }
    tag.set_comment(description);
    if let Some(track_nr) = track_nr {
        tag.set_track(track_nr.into());
    }

    if let Some(mut cover) = cover {
        if crop_cover && !cover.is_square {
            cover = cover.crop()?;
        }
        let mut picture = Picture::from_reader(&mut Cursor::new(cover.data))?;
        picture.set_pic_type(PictureType::CoverFront);
        tag.set_picture(0, picture);
    }

    tag.save_to_path(file, WriteOptions::default())?;
    Ok(())
}

fn extract_yt_release_date(
    description: &str,
    publish_date: Option<OffsetDateTime>,
) -> Option<Date> {
    static RELEASE_DATE_REGEX: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"Released on: (\d{4}-\d{2}-\d{2})").expect("the pattern is a valid constant")
    });

    RELEASE_DATE_REGEX
        .captures(description)
        .and_then(|cap| {
            let raw_date = &cap[1];
            Date::parse(raw_date, YMD_FORMAT).ok()
        })
        .map(|release_date| {
            if let Some(upload_date) = publish_date {
                // Prefer the video upload date if it lies within 4 days of the release date
                let upload_date = upload_date.date();
                let diff = (upload_date - release_date).abs();
                if diff < time::Duration::days(4) {
                    return upload_date;
                }
            }
            release_date
        })
        .or_else(|| publish_date.map(|d| d.date()))
}
