//! Metadata and cover images of audio files

use std::io::Cursor;
use std::num::NonZeroU32;
use std::path::Path;

use lofty::config::WriteOptions;
use lofty::picture::Picture;
use lofty::prelude::*;
use lofty::tag::Tag;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::header;
use rustypipe::model::richtext::ToPlaintext;
use rustypipe::model::{TrackItem, VideoDetails, VideoPlayerDetails};
use time::{Date, OffsetDateTime};

use crate::error::{DownloadError, Result};
use crate::query::DownloadQuery;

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
        self.apply_audio_tags(file, details, player_details, track.track, track_nr)
            .await
    }

    async fn apply_audio_tags(
        &self,
        file: &Path,
        details: VideoDetails,
        player_details: &VideoPlayerDetails,
        track: TrackItem,
        track_nr: Option<u16>,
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

                    tagged_file.primary_tag_mut()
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

        // For YTM tracks the music details contain a high quality, square cover image, but for music videos
        // the cover images are cropped and of worse resolution.
        // Therefore we switch to the thumbnails from the player data if the music details contain no square
        // thumbnails.
        let thumbnail_music = track.cover.into_iter().max_by_key(|c| c.height);
        let thumbnail = if thumbnail_music
            .as_ref()
            .map(|tn| tn.height == tn.width)
            .unwrap_or_default()
        {
            thumbnail_music
        } else {
            let thumbnail_player = player_details
                .thumbnail
                .iter()
                .max_by_key(|c| c.height)
                .cloned();
            thumbnail_player.or(thumbnail_music)
        };

        if let Some(thumbnail) = thumbnail {
            // Attempt to get the higher resolution, uncropped maxresdefault.jpg thumbnail if available
            let mut resp = None;
            if thumbnail.height != thumbnail.width {
                if let Ok(x) = self
                    .dl
                    .i
                    .http
                    .get(format!(
                        "https://i.ytimg.com/vi/{}/maxresdefault.jpg",
                        track.id
                    ))
                    .send()
                    .await?
                    .error_for_status()
                {
                    resp = Some(x);
                }
            }

            let resp = match resp {
                Some(resp) => resp,
                None => self
                    .dl
                    .i
                    .http
                    .get(thumbnail.url)
                    .send()
                    .await?
                    .error_for_status()?,
            };

            let img_type = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|fmt| fmt.to_str().ok())
                .and_then(image::ImageFormat::from_mime_type);
            let img_bts = resp.bytes().await?;

            let mut lofty_img = if self.dl.i.crop_cover {
                // Crop cover image if it is not square
                if thumbnail.height != thumbnail.width {
                    let mut img = if let Some(fmt) = img_type {
                        image::load_from_memory_with_format(&img_bts, fmt)?
                    } else {
                        image::load_from_memory(&img_bts)?
                    };

                    let crop = smartcrop::find_best_crop_no_borders(
                        &img,
                        NonZeroU32::MIN,
                        NonZeroU32::MIN,
                    )
                    .map_err(|e| DownloadError::AudioTag(format!("image crop: {e}").into()))?
                    .crop;
                    img = img.crop_imm(crop.x, crop.y, crop.width, crop.height);
                    let mut enc_bts = Vec::new();
                    img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                        &mut enc_bts,
                        90,
                    ))?;
                    let mut rd = Cursor::new(enc_bts);
                    Picture::from_reader(&mut rd)?
                } else {
                    let mut rd = Cursor::new(img_bts);
                    Picture::from_reader(&mut rd)?
                }
            } else {
                let mut rd = Cursor::new(img_bts);
                Picture::from_reader(&mut rd)?
            };

            lofty_img.set_pic_type(lofty::picture::PictureType::CoverFront);
            tag.set_picture(0, lofty_img);
        }

        tag.save_to_path(file, WriteOptions::default())?;
        Ok(())
    }
}

fn extract_yt_release_date(
    description: &str,
    publish_date: Option<OffsetDateTime>,
) -> Option<Date> {
    static RELEASE_DATE_REGEX: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"Released on: (\d{4}-\d{2}-\d{2})").expect("the pattern is a valid constant"));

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
