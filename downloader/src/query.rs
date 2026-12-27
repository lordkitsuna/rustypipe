//! A single download, from fetching the player to the finished file

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(feature = "indicatif")]
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::StatusCode;
use rustypipe::client::ClientType;
use rustypipe::model::traits::FileFormat;
use rustypipe::model::{AudioCodec, AudioStream, VideoPlayer, VideoStream};
use rustypipe::param::StreamFilter;
use tokio::fs;

use crate::convert;
use crate::dest::DownloadDest;
use crate::downloader::Downloader;
use crate::error::{DownloadError, Result};
use crate::transfer::{StreamDownload, Transfer};
use crate::util;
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
    /// Fetched video player data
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
    /// Note that the file extension may be changed to fit the requested video/audio format.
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
    /// Note that the file extension may be changed to fit the requested video/audio format.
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

        let mut failed_client = None;
        let mut n = 0;
        loop {
            let err = match self
                .download_attempt(
                    failed_client,
                    #[cfg(feature = "indicatif")]
                    n,
                    #[cfg(feature = "indicatif")]
                    pb.as_ref(),
                )
                .await
            {
                Ok(res) => return Ok(res),
                Err(e) => e,
            };

            match &err {
                DownloadError::Forbidden { client_type, .. } => failed_client = Some(*client_type),
                e if e.is_transient() => {}
                _ => return Err(err),
            }
            if n >= self.dl.i.n_retries {
                return Err(err);
            }

            n += 1;
            tracing::warn!("Retry attempt #{}. Error: {}", n, err);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn download_attempt(
        &self,
        failed_client: Option<ClientType>,
        #[cfg(feature = "indicatif")] n: u32,
        #[cfg(feature = "indicatif")] pb: Option<&ProgressBar>,
    ) -> Result<DownloadResult> {
        let filter = self.filter.as_ref().unwrap_or(&self.dl.i.filter);
        let video_format = self.video_format.unwrap_or(self.dl.i.video_format);

        if self.dl.i.path_precheck {
            self.check_existing(filter, video_format)?;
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
                let n = util::without_controls(n);
                pb.set_message(format!("Fetching player data for {n}{attempt_suffix}"));
            } else {
                pb.set_message(format!("Fetching player data{attempt_suffix}"));
            }
        }

        let q = self.dl.i.rp.query();

        let client_types = client_order(
            self.client_types
                .as_deref()
                .or(self.dl.i.client_types.as_deref())
                .unwrap_or(q.player_client_order()),
            failed_client,
        );
        let player_data = q.player_from_clients(&self.video.id, &client_types).await?;
        let user_agent = q.user_agent(player_data.client_type);

        // Select streams to download
        let (video, audio) = player_data.select_video_audio_stream(filter);
        if let Some(notice) = missing_stream(&player_data, filter, video, audio) {
            tracing::warn!("[{}]: {notice}", self.video.id);
        }

        let extension = match (video, audio.map(|a| a.codec)) {
            (Some(_), _) => video_format.extension(),
            (None, Some(AudioCodec::Mp4a)) => "m4a",
            (None, Some(AudioCodec::Opus)) => "opus",
            (None, Some(AudioCodec::Ac3)) => "ac3",
            (None, Some(AudioCodec::Ec3)) => "eac3",
            (None, Some(_)) => return Err(DownloadError::Source("unknown audio codec".into())),
            (None, None) => {
                let reason = if player_data.drm.is_some() {
                    "video is DRM-protected"
                } else {
                    "no stream found"
                };
                return Err(DownloadError::Source(reason.into()));
            }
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
        let output_path = self.dest.output_path(&pv, extension);

        // A playlist can contain a video twice. Both downloads would append to the same
        // temporary files, whose names differ from this one only in the extension.
        let reservation = self.dl.i.active.reserve(output_path.with_extension(""));
        if reservation.is_none() || output_path.exists() {
            return Err(DownloadError::Exists(output_path));
        }
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).await?;
        }

        let mut downloads: Vec<StreamDownload> = Vec::new();

        if let Some(v) = video {
            downloads.push(StreamDownload {
                file: stream_path(
                    &output_path,
                    &pv.id,
                    &format!("video{}", v.itag),
                    v.size,
                    v.format.extension(),
                ),
                url: v.url.clone(),
            });
        }
        if let Some(a) = audio {
            downloads.push(StreamDownload {
                file: stream_path(
                    &output_path,
                    &pv.id,
                    &format!("audio{}", a.itag),
                    Some(a.size),
                    a.format.extension(),
                ),
                url: a.url.clone(),
            });
        }

        for d in &downloads {
            util::parse_public_url(&d.url)?;
        }

        #[cfg(feature = "indicatif")]
        let shown_name = util::without_controls(&name);
        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            pb.set_message(format!("Downloading {shown_name}{attempt_suffix}"));
        }
        Transfer {
            http: &self.dl.i.http,
            user_agent: &user_agent,
            #[cfg(feature = "indicatif")]
            progress: pb,
        }
        .download_streams(&downloads)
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
        if let Some(pb) = pb {
            pb.set_message(format!("Converting {shown_name}"));
            pb.set_style(
                ProgressStyle::with_template("{msg}\n{spinner:.green} [{elapsed_precise}]")
                    .expect("the template is a valid constant"),
            );
            pb.enable_steady_tick(Duration::from_millis(500));
        }

        // The output gets its name when it is complete. An unfinished one would count as
        // already downloaded the next time.
        let unfinished_path = output_path.with_extension(format!("part.{extension}"));
        let finished = async {
            convert::convert_streams(&downloads, &unfinished_path, &self.dl.i.ffmpeg, &name)
                .await?;

            #[cfg(feature = "audiotag")]
            if self.dl.i.audio_tag && video.is_none() {
                if matches!(extension, "m4a" | "opus") {
                    self.tag_audio_file(
                        &unfinished_path,
                        details,
                        &player_data.details,
                        self.video.track_nr,
                    )
                    .await?;
                } else {
                    let id = &self.video.id;
                    tracing::warn!("[{id}]: {extension} files cannot hold tags or a cover");
                }
            }

            fs::rename(&unfinished_path, &output_path).await?;
            Ok::<(), DownloadError>(())
        }
        .await;

        #[cfg(feature = "indicatif")]
        if let Some(pb) = pb {
            pb.disable_steady_tick();
        }
        if let Err(e) = finished {
            // The next attempt overwrites the file if it cannot be removed
            _ = fs::remove_file(&unfinished_path).await;
            return Err(e);
        }

        // Delete original files
        for d in &downloads {
            if let Err(e) = fs::remove_file(&d.file).await {
                tracing::warn!("could not remove {}: {e}", d.file.display());
            }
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

    /// Fail if the destination predicted from the known metadata exists
    fn check_existing(
        &self,
        filter: &StreamFilter,
        video_format: DownloadVideoFormat,
    ) -> Result<()> {
        if self.video.name.is_none() {
            return Ok(());
        }
        let extensions = if filter.is_video_none() {
            vec!["m4a", "opus", "ac3", "eac3"]
        } else {
            vec![video_format.extension()]
        };
        for extension in extensions {
            let path = self.dest.output_path(&self.video, extension);
            if path.is_file() {
                return Err(DownloadError::Exists(path));
            }
        }
        Ok(())
    }
}

/// What the finished file lacks because no stream fits the filter
fn missing_stream(
    player: &VideoPlayer,
    filter: &StreamFilter,
    video: Option<&VideoStream>,
    audio: Option<&AudioStream>,
) -> Option<&'static str> {
    match (video, audio) {
        (None, Some(_)) if !filter.is_video_none() => {
            Some("no video stream found, downloading only the sound")
        }
        // The other video streams contain the sound
        (Some(video), None)
            if player
                .video_only_streams
                .iter()
                .any(|stream| std::ptr::eq(stream, video)) =>
        {
            Some("no audio stream found, the video will have no sound")
        }
        _ => None,
    }
}

/// Temporary file of a stream
///
/// A file with this name is resumed, or used as it is if it is complete, so the name has to tell
/// all streams apart. The output path can be the same for several videos, and a video can have
/// several streams with the same itag (languages, stable volume), which differ in their size.
fn stream_path(
    output: &Path,
    video_id: &str,
    stream: &str,
    size: Option<u64>,
    extension: &str,
) -> PathBuf {
    let id = filenamify::filenamify(video_id.to_owned());
    let size = size.map(|size| format!("-{size}")).unwrap_or_default();
    output.with_extension(format!("{id}.{stream}{size}{extension}"))
}

/// Order of the clients for the next attempt: after a failure, start with the one that
/// follows the failed client
fn client_order(clients: &[ClientType], failed: Option<ClientType>) -> Cow<'_, [ClientType]> {
    let mut order = Cow::Borrowed(clients);
    if let Some(pos) = failed.and_then(|failed| clients.iter().position(|c| *c == failed)) {
        if pos + 1 < clients.len() {
            order.to_mut().rotate_left(pos + 1);
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use rustypipe::client::RustyPipe;
    use temp_testdir::TempDir;

    use super::*;

    #[test]
    fn missing_streams_are_noticed() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../testfiles/player_model/surround.json"
        );
        let json = std::fs::read_to_string(path).unwrap();
        let mut player = serde_json::from_str::<VideoPlayer>(&json).unwrap();
        let notice = |player: &VideoPlayer, filter: StreamFilter| {
            let (video, audio) = player.select_video_audio_stream(&filter);
            missing_stream(player, &filter, video, audio)
        };

        // Without a fitting audio stream, the stream with picture and sound is taken
        assert_eq!(notice(&player, StreamFilter::new()), None);
        assert_eq!(notice(&player, StreamFilter::new().audio_codecs([])), None);
        assert_eq!(notice(&player, StreamFilter::new().no_video()), None);
        let only_sound = notice(&player, StreamFilter::new().video_codecs([]));
        assert!(only_sound.is_some(), "the picture is missing");

        player.video_streams.clear();
        assert_eq!(notice(&player, StreamFilter::new()), None);
        let no_sound = notice(&player, StreamFilter::new().audio_codecs([]));
        assert!(no_sound.is_some(), "the sound is missing");
    }

    #[test]
    fn existing_audio_file_is_found() {
        let rp = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .build()
            .unwrap();
        let dl = Downloader::new(&rp);
        let filter = StreamFilter::new().no_video();

        for extension in ["m4a", "opus", "ac3", "eac3"] {
            let dir = TempDir::default();
            let video = DownloadVideo {
                id: "5en96GIijXk".to_owned(),
                name: Some("a".to_owned()),
                ..Default::default()
            };
            let query = dl.video(video).to_dir(dir.to_path_buf());
            query
                .check_existing(&filter, DownloadVideoFormat::Mp4)
                .unwrap();

            let file = dir.join(format!("a [5en96GIijXk].{extension}"));
            std::fs::write(&file, "").unwrap();
            let error = query
                .check_existing(&filter, DownloadVideoFormat::Mp4)
                .unwrap_err();
            assert!(
                matches!(&error, DownloadError::Exists(path) if *path == file),
                "got {error}"
            );
        }
    }

    #[test]
    fn stream_files_are_not_mixed_up() {
        let output = Path::new("music/Intro.opus");
        let path = |id, size| stream_path(output, id, "audio251", size, ".webm");

        let first = path("5en96GIijXk", Some(18_972_392));
        assert_eq!(
            first,
            Path::new("music/Intro.5en96GIijXk.audio251-18972392.webm")
        );
        // Another video with the same title, and the same itag with stable volume
        assert_ne!(first, path("a3Fo1vYyiDw", Some(18_972_392)));
        assert_ne!(first, path("5en96GIijXk", Some(18_980_814)));

        assert_eq!(path("../a", None).parent(), output.parent());
    }
}
