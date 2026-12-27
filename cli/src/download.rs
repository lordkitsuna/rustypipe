//! The `download` command

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use futures_util::stream::{self, StreamExt};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::{AudioCodec, UrlTarget};
use rustypipe::param::StreamFilter;
use rustypipe_downloader::{
    DownloadError, DownloadQuery, DownloadResult, DownloadVideo, Downloader, DownloaderBuilder,
};

use crate::args::{DownloadArgs, DownloadTarget};
use crate::output::cut_notice;

pub async fn run(rp: &RustyPipe, args: DownloadArgs, multi: MultiProgress) -> anyhow::Result<()> {
    let DownloadArgs {
        id,
        target,
        resolution,
        audio,
        parallel,
        music,
        limit,
        client_type,
    } = args;
    let url_target = rp.query().resolve_string(&id, false).await?;

    let mut dl = DownloaderBuilder::new()
        .rustypipe(rp)
        .multi_progress(multi.clone())
        .path_precheck();
    if audio {
        dl = dl.audio_tag().crop_cover();
    }
    let dl = dl.stream_filter(stream_filter(resolution, audio)).build();

    let cts = client_type.map(|c| c.into_iter().map(ClientType::from).collect::<Vec<_>>());

    match url_target {
        UrlTarget::Video { id, .. } => {
            download_video(&dl, &id, &target, cts.as_deref()).await?;
        }
        UrlTarget::Channel { id } => {
            target.check_multiple()?;
            let mut channel = rp.query().channel_videos(id).await?;
            channel.content.extend_limit(&rp.query(), limit).await?;
            warn_if_cut(
                limit,
                channel.content.items.len(),
                channel.content.is_exhausted(),
            );
            let videos = channel
                .content
                .items
                .into_iter()
                .take(limit)
                .map(|v| DownloadVideo::from_entity(&v))
                .collect();
            download_videos(&dl, videos, &target, parallel, cts.as_deref(), multi).await?;
        }
        UrlTarget::Playlist { id } => {
            target.check_multiple()?;
            let videos = if music {
                let mut playlist = rp.query().music_playlist(id).await?;
                playlist.tracks.extend_limit(&rp.query(), limit).await?;
                warn_if_cut(
                    limit,
                    playlist.tracks.items.len(),
                    playlist.tracks.is_exhausted(),
                );
                playlist
                    .tracks
                    .items
                    .into_iter()
                    .take(limit)
                    .map(|v| DownloadVideo::from_track(&v))
                    .collect()
            } else {
                let mut playlist = rp.query().playlist(id).await?;
                playlist.videos.extend_limit(&rp.query(), limit).await?;
                warn_if_cut(
                    limit,
                    playlist.videos.items.len(),
                    playlist.videos.is_exhausted(),
                );
                playlist
                    .videos
                    .items
                    .into_iter()
                    .take(limit)
                    .map(|v| DownloadVideo::from_entity(&v))
                    .collect()
            };
            download_videos(&dl, videos, &target, parallel, cts.as_deref(), multi).await?;
        }
        UrlTarget::Album { id } => {
            target.check_multiple()?;
            let album = rp.query().music_album(id).await?;
            warn_if_cut(limit, album.tracks.len(), true);
            let videos = album
                .tracks
                .into_iter()
                .take(limit)
                .map(|v| DownloadVideo::from_track(&v))
                .collect();
            download_videos(&dl, videos, &target, parallel, cts.as_deref(), multi).await?;
        }
    }
    Ok(())
}

fn stream_filter(resolution: Option<u32>, audio: bool) -> StreamFilter {
    let filter = StreamFilter::new();
    match resolution {
        _ if audio || resolution == Some(0) => filter
            .no_video()
            // Dolby files cannot hold tags
            .audio_codecs([AudioCodec::Mp4a, AudioCodec::Opus]),
        Some(resolution) => filter.video_max_res(resolution),
        None => filter,
    }
}

/// Say that not all videos of a list are downloaded
fn warn_if_cut(limit: usize, n_fetched: usize, exhausted: bool) {
    if let Some(notice) = cut_notice(n_fetched.min(limit), n_fetched, exhausted) {
        tracing::warn!("downloading {notice}");
    }
}

impl DownloadTarget {
    /// Fail if several videos would get the same name
    fn check_multiple(&self) -> anyhow::Result<()> {
        if self.output_file.is_some() {
            anyhow::bail!("Cannot download multiple videos to a single file");
        }
        if let Some(template) = &self.template {
            if !template.contains("{id}") && !template.contains("{title}") {
                anyhow::bail!("Template must contain {{id}} or {{title}} variables");
            }
        }
        Ok(())
    }

    fn apply(&self, q: DownloadQuery) -> DownloadQuery {
        if let Some(output_file) = &self.output_file {
            q.to_file(output_file)
        } else if let Some(output) = &self.output {
            q.to_dir(output)
        } else if let Some(template) = &self.template {
            q.to_template(template)
        } else {
            q
        }
    }
}

async fn download_video(
    dl: &Downloader,
    id: &str,
    target: &DownloadTarget,
    client_types: Option<&[ClientType]>,
) -> anyhow::Result<()> {
    let mut q = target.apply(dl.id(id));
    if let Some(client_types) = client_types {
        q = q.client_types(client_types);
    }
    check_download(id, q.download().await)
}

/// Turn a failed download into an error. An existing file is only reported.
fn check_download(id: &str, res: Result<DownloadResult, DownloadError>) -> anyhow::Result<()> {
    match res {
        Ok(_) => Ok(()),
        Err(e @ DownloadError::Exists(_)) => {
            tracing::error!("[{id}]: {e}");
            Ok(())
        }
        Err(e) => Err(anyhow::anyhow!("[{id}]: {e}")),
    }
}

async fn download_videos(
    dl: &Downloader,
    videos: Vec<DownloadVideo>,
    target: &DownloadTarget,
    parallel: NonZeroUsize,
    client_types: Option<&[ClientType]>,
    multi: MultiProgress,
) -> anyhow::Result<()> {
    // Indicatif setup
    let main = multi.add(ProgressBar::new(
        videos.len().try_into().unwrap_or_default(),
    ));

    main.set_style(
        ProgressStyle::default_bar()
            .template("Downloaded {pos:>}/{len} Videos [{wide_bar:.blue}]")
            .expect("the template is a valid constant")
            .progress_chars("#>-"),
    );
    main.tick();

    let n_failed = Arc::new(AtomicUsize::default());

    stream::iter(videos)
        .for_each_concurrent(parallel.get(), |video| {
            let dl = dl.clone();
            let main = main.clone();
            let id = video.id().to_owned();
            let n_failed = n_failed.clone();

            let mut q = target.apply(dl.video(video));
            if let Some(client_types) = client_types {
                q = q.client_types(client_types);
            }

            async move {
                match q.download().await {
                    Ok(_) => main.inc(1),
                    // Usually from an earlier run, but another video can have the same name
                    Err(e @ DownloadError::Exists(_)) => {
                        tracing::info!("[{id}]: skipped, {e}");
                    }
                    Err(e) => {
                        tracing::error!("[{id}]: {e}");
                        n_failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
        .await;

    let n_failed = n_failed.load(Ordering::Relaxed);
    if n_failed > 0 {
        anyhow::bail!("{n_failed} downloads failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{self, Write};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use rustypipe::model::{UserItem, VideoPlayer};

    use super::*;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn skipped_videos_are_named() {
        let dir = std::env::temp_dir().join(format!("rustypipe-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Intro.mp4"), "").unwrap();

        let rp = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .build()
            .unwrap();
        let dl = DownloaderBuilder::new()
            .rustypipe(&rp)
            .path_precheck()
            .build();
        // Any entity will do, it is not fetched
        let video = DownloadVideo::from_entity(&UserItem {
            id: "5en96GIijXk".to_owned(),
            name: "Intro".to_owned(),
            handle: None,
            avatar: Vec::new(),
        });
        let target = DownloadTarget {
            output: None,
            output_file: None,
            template: Some(format!("{}/{{title}}", dir.display())),
        };

        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        let result = download_videos(
            &dl,
            vec![video],
            &target,
            NonZeroUsize::MIN,
            None,
            MultiProgress::new(),
        )
        .await;
        drop(guard);
        fs::remove_dir_all(&dir).unwrap();

        result.unwrap();
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(log.contains("[5en96GIijXk]: skipped"), "got {log}");
    }

    #[test]
    fn audio_downloads_can_be_tagged() {
        // This video has Dolby sound
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../testfiles/player_model/surround.json"
        );
        let json = fs::read_to_string(path).unwrap();
        let player = serde_json::from_str::<VideoPlayer>(&json).unwrap();

        for (resolution, audio) in [(None, true), (Some(720), true), (Some(0), false)] {
            let filter = stream_filter(resolution, audio);
            let (video, audio) = player.select_video_audio_stream(&filter);
            assert!(video.is_none(), "audio only");
            let codec = audio.unwrap().codec;
            assert!(
                matches!(codec, AudioCodec::Mp4a | AudioCodec::Opus),
                "got {codec:?}"
            );
        }
        let (video, _) = player.select_video_audio_stream(&stream_filter(Some(720), false));
        assert_eq!(video.unwrap().height, 720);
    }

    #[test]
    fn failed_download_is_an_error() {
        check_download("id", Err(DownloadError::Source("no stream found".into()))).unwrap_err();
        check_download("id", Err(DownloadError::Exists(PathBuf::from("a.mp4")))).unwrap();
    }
}
