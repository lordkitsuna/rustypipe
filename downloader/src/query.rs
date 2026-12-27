//! A single download, from fetching the player to the finished file

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(feature = "indicatif")]
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::StatusCode;
use rustypipe::client::ClientType;
use rustypipe::model::traits::FileFormat;
use rustypipe::model::{AudioCodec, VideoPlayer};
use rustypipe::param::StreamFilter;
use tokio::fs;

use crate::convert;
use crate::dest::DownloadDest;
use crate::downloader::Downloader;
use crate::error::{DownloadError, Result};
use crate::transfer::{self, StreamDownload};
use crate::video::{DownloadVideo, DownloadVideoFormat};

/// Download query
pub struct DownloadQuery {
    /// RustyPipe Downloader
    pub(crate) dl: Downloader,
    /// Video to download
    pub(crate) video: DownloadVideo,
    /// Destination
    pub(crate) dest: DownloadDest,
    /// Progress bar
    #[cfg(feature = "indicatif")]
    pub(crate) progress: Option<ProgressBar>,
    /// Stream filter
    pub(crate) filter: Option<StreamFilter>,
    /// Target video format
    pub(crate) video_format: Option<DownloadVideoFormat>,
    /// Client types for fetching videos
    pub(crate) client_types: Option<Vec<ClientType>>,
}

/// Output data from downloading a video
pub struct DownloadResult {
    /// Download destination path
    pub dest: PathBuf,
    /// Fetched vvideo player data
    pub player_data: VideoPlayer,
}

impl DownloadQuery {
    /// Update the video format from the given path extension
    ///
    /// The video format is not updated if it was already manually set
    fn update_video_format(&mut self, path: &Path) {
        if self.video_format.is_none() {
            self.video_format = path
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(DownloadVideoFormat::from_extension);
        }
    }

    /// Download to the given file
    ///
    /// Note that the file extension may be changed to fit the reuested video/audio format.
    /// Refer to the [`DownloadResult`] to get the actual path after downloading.
    #[must_use]
    pub fn to_file<P: Into<PathBuf>>(mut self, file: P) -> Self {
        let file = file.into();
        self.update_video_format(&file);
        self.dest = DownloadDest::File(file);
        self
    }

    /// Download to the given directory
    ///
    /// The filename is created by this template: `{track} {title} [{id}]`.
    ///
    /// You can use a custom filename template using [`DownloadQuery::to_template`]
    #[must_use]
    pub fn to_dir<P: Into<PathBuf>>(mut self, dir: P) -> Self {
        self.dest = DownloadDest::Dir(dir.into());
        self
    }

    /// Download to a path determined by a template
    ///
    /// Templates are paths that may contain variables for video metadata.
    ///
    /// ## Variables
    /// - `{id}` Video ID
    /// - `{title}` Video title
    /// - `{channel}` Channel name
    /// - `{channel_id}` Channel ID
    /// - `{album}` Album
    /// - `{album_id}` Album ID
    /// - `{track}` Track number
    ///
    /// Whitespace between template variables is automatically removed if a variable
    /// contains no data (e.g. `{track} {name}` is equal to `{name}` if a video without
    /// track number is downloaded).
    ///
    /// Note that the file extension may be changed to fit the reuested video/audio format.
    /// Refer to the [`DownloadResult`] to get the actual path after downloading.
    #[must_use]
    pub fn to_template<P: Into<PathBuf>>(mut self, tmpl: P) -> Self {
        let tmpl = tmpl.into();
        self.update_video_format(&tmpl);
        self.dest = DownloadDest::Template(tmpl);
        self
    }

    /// Show the progress of this download using a Indicatif [`ProgressBar`]
    #[cfg(feature = "indicatif")]
    #[cfg_attr(docsrs, doc(cfg(feature = "indicatif")))]
    #[must_use]
    pub fn progress_bar(mut self, progress: ProgressBar) -> Self {
        self.progress = Some(progress);
        self
    }

    /// Set a [`StreamFilter`] for choosing a stream to be downloaded
    #[must_use]
    pub fn stream_filter(mut self, filter: StreamFilter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// Set the [`DownloadVideoFormat`] of downloaded videos
    #[must_use]
    pub fn video_format(mut self, video_format: DownloadVideoFormat) -> Self {
        self.video_format = Some(video_format);
        self
    }

    /// Set the [`ClientType`] used to fetch the YT player
    #[must_use]
    pub fn client_type(mut self, client_type: ClientType) -> Self {
        self.client_types = Some(vec![client_type]);
        self
    }

    /// Set a list of client types used to fetch the YT player
    ///
    /// The clients are used in the given order. If a client cannot fetch the requested video,
    /// an attempt is made with the next one.
    #[must_use]
    pub fn client_types<T: Into<Vec<ClientType>>>(mut self, client_types: T) -> Self {
        self.client_types = Some(client_types.into());
        self
    }

    /// Download the video
    ///
    /// If no download path is set, the video is downloaded to the current directory
    /// with a filename created by this template: `{track} {title} [{id}]`.
    #[tracing::instrument(skip(self), level="error", fields(id = self.video.id))]
    pub async fn download(&self) -> Result<DownloadResult> {
        let mut last_err = None;
        let mut failed_client = None;

        // Progress bar
        #[cfg(feature = "indicatif")]
        let pb = match &self.progress {
            Some(progress) => Some(progress.clone()),
            None => self.dl.i.multi.clone().map(|m| {
                let pb = ProgressBar::new(1);
                pb.set_style(self.dl.i.progress_style.clone());
                m.add(pb)
            }),
        };

        for n in 0..=self.dl.i.n_retries {
            let err = match self
                .download_attempt(
                    n,
                    failed_client,
                    #[cfg(feature = "indicatif")]
                    &pb,
                )
                .await
            {
                Ok(res) => return Ok(res),
                Err(DownloadError::Forbidden {
                    client_type,
                    visitor_data,
                }) => {
                    failed_client = Some(client_type);
                    DownloadError::Forbidden {
                        client_type,
                        visitor_data,
                    }
                }
                Err(DownloadError::Http(e)) => {
                    if !e.is_timeout() {
                        return Err(DownloadError::Http(e));
                    }
                    DownloadError::Http(e)
                }
                Err(e) => return Err(e),
            };

            if n != self.dl.i.n_retries {
                tracing::warn!("Retry attempt #{}. Error: {}", n + 1, err);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            last_err = Some(err);
        }
        Err(last_err.unwrap())
    }

    async fn download_attempt(
        &self,
        #[allow(unused_variables)] n: u32,
        failed_client: Option<ClientType>,
        #[cfg(feature = "indicatif")] pb: &Option<ProgressBar>,
    ) -> Result<DownloadResult> {
        let filter = self.filter.as_ref().unwrap_or(&self.dl.i.filter);
        let video_format = self.video_format.unwrap_or(self.dl.i.video_format);

        // Check if already downloaded
        if self.video.name.is_some() && self.dl.i.path_precheck {
            let op = self.dest.get_dest_path(&self.video);

            if filter.is_video_none() {
                for ext in ["m4a", "opus"] {
                    let p = op.with_extension(ext);
                    if p.is_file() {
                        return Err(DownloadError::Exists(p));
                    }
                }
            } else {
                let p = op.with_extension(video_format.extension());
                if p.is_file() {
                    return Err(DownloadError::Exists(p));
                }
            }
        }

        #[cfg(feature = "indicatif")]
        let attempt_suffix = if n > 0 {
            format!(" (retry #{n})")
        } else {
            String::new()
        };
        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            if let Some(n) = &self.video.name {
                pb.set_message(format!("Fetching player data for {n}{attempt_suffix}"));
            } else {
                pb.set_message(format!("Fetching player data{attempt_suffix}"));
            }
        }

        let q = self.dl.i.rp.query();

        let mut client_types = Cow::Borrowed(
            self.client_types
                .as_ref()
                .or(self.dl.i.client_types.as_ref())
                .map(Vec::as_slice)
                .unwrap_or(q.player_client_order()),
        );

        // If the last download failed, try another client if possible
        if let Some(failed_client) = failed_client {
            if let Some(pos) = client_types.iter().position(|c| c == &failed_client) {
                let p2 = pos + 1;
                if p2 < client_types.len() {
                    let mut v = client_types[p2..].to_vec();
                    v.extend(&client_types[..p2]);
                    client_types = v.into();
                }
            }
        }

        let player_data = q.player_from_clients(&self.video.id, &client_types).await?;
        let user_agent = q.user_agent(player_data.client_type);

        // Select streams to download
        let (video, audio) = player_data.select_video_audio_stream(filter);

        if video.is_none() && audio.is_none() {
            if player_data.drm.is_some() {
                return Err(DownloadError::Source("video is DRM-protected".into()));
            }
            return Err(DownloadError::Source("no stream found".into()));
        }

        let extension = match video {
            Some(_) => video_format.extension(),
            None => match audio {
                Some(audio) => match audio.codec {
                    AudioCodec::Mp4a => "m4a",
                    AudioCodec::Opus => "opus",
                    AudioCodec::Ac3 => "ac3",
                    AudioCodec::Ec3 => "eac3",
                    _ => return Err(DownloadError::Source("unknown audio codec".into())),
                },
                None => unreachable!(),
            },
        };

        let (name, details) = match &player_data.details.name {
            Some(n) => (n.to_owned(), None),
            None => {
                let details = self.dl.i.rp.query().video_details(&self.video.id).await?;
                (details.name.to_owned(), Some(details))
            }
        };

        let pv = DownloadVideo {
            id: player_data.details.id.to_owned(),
            name: Some(name.to_owned()),
            channel_id: Some(player_data.details.channel_id.to_owned()),
            channel_name: player_data
                .details
                .channel_name
                .clone()
                .or(details.as_ref().map(|d| d.channel.name.to_owned())),
            album_id: self.video.album_id.to_owned(),
            album_name: self.video.album_name.to_owned(),
            track_nr: self.video.track_nr,
        };
        let output_path = self.dest.get_dest_path(&pv).with_extension(extension);

        if output_path.exists() {
            return Err(DownloadError::Exists(output_path));
        }
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut downloads: Vec<StreamDownload> = Vec::new();

        if let Some(v) = video {
            downloads.push(StreamDownload {
                file: output_path.with_extension(format!("video{}", v.format.extension())),
                url: v.url.clone(),
                video_codec: Some(v.codec),
                audio_codec: None,
            });
        }
        if let Some(a) = audio {
            downloads.push(StreamDownload {
                file: output_path.with_extension(format!("audio{}", a.format.extension())),
                url: a.url.clone(),
                video_codec: None,
                audio_codec: Some(a.codec),
            });
        }

        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            pb.set_message(format!("Downloading {name}{attempt_suffix}"))
        }
        let downloads = transfer::download_streams(
            downloads,
            &self.dl.i.http,
            &user_agent,
            #[cfg(feature = "indicatif")]
            pb.clone(),
        )
        .await
        .map_err(|e| {
            if let DownloadError::Http(e) = &e {
                if e.status() == Some(StatusCode::FORBIDDEN) {
                    // 403 errors may occur due to bad visitor data IDs
                    if let Some(vd) = &player_data.visitor_data {
                        q.remove_visitor_data(vd);
                    }
                    return DownloadError::Forbidden {
                        client_type: player_data.client_type,
                        visitor_data: player_data.visitor_data.clone(),
                    };
                }
            }
            e
        })?;

        #[cfg(feature = "indicatif")]
        if let Some(pb) = &pb {
            pb.set_message(format!("Converting {name}"));
            pb.set_style(
                ProgressStyle::with_template("{msg}\n{spinner:.green} [{elapsed_precise}]")
                    .unwrap(),
            );
            pb.enable_steady_tick(Duration::from_millis(500));
        }

        convert::convert_streams(&downloads, &output_path, &self.dl.i.ffmpeg, &name).await?;

        // Tag audio file
        #[cfg(feature = "audiotag")]
        if self.dl.i.audio_tag && video.is_none() && matches!(extension, "m4a" | "opus") {
            let (details, track) = match details {
                Some(d) => (d, self.dl.i.rp.query().music_details(&self.video.id).await?),
                None => {
                    let q = self.dl.i.rp.query();
                    tokio::try_join!(
                        q.video_details(&self.video.id),
                        q.music_details(&self.video.id)
                    )?
                }
            };
            self.apply_audio_tags(
                &output_path,
                details,
                &player_data.details,
                track.track,
                pv.track_nr,
            )
            .await?;
        }

        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            pb.disable_steady_tick();
        }

        // Delete original files
        for d in &downloads {
            fs::remove_file(&d.file).await?;
        }

        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            pb.finish_and_clear();
        }
        Ok(DownloadResult {
            dest: output_path,
            player_data,
        })
    }
}
