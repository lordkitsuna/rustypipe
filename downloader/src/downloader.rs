//! The configured downloader and its builder

use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "indicatif")]
use indicatif::{MultiProgress, ProgressStyle};
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder};
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::traits::YtEntity;
use rustypipe::model::TrackItem;
use rustypipe::param::StreamFilter;

use crate::dest::DownloadDest;
use crate::query::DownloadQuery;
use crate::reservation::ActivePaths;
use crate::util;
use crate::video::{DownloadVideo, DownloadVideoFormat};

/// Longest time without any data from the server
const NETWORK_TIMEOUT: Duration = Duration::from_secs(20);
/// Most redirects followed for one request
const REDIRECT_LIMIT: usize = 10;

/// RustyPipe audio/video downloader
///
/// The downloader uses an [`Arc`] internally, so if you are using the client
/// at multiple locations, you can just clone it.
#[derive(Clone)]
pub struct Downloader {
    pub(crate) i: Arc<DownloaderInner>,
}

/// Builder to construct a new downloader
pub struct DownloaderBuilder {
    rp: Option<RustyPipe>,
    ffmpeg: String,
    #[cfg(feature = "indicatif")]
    multi: Option<MultiProgress>,
    #[cfg(feature = "indicatif")]
    progress_style: Option<ProgressStyle>,
    filter: StreamFilter,
    video_format: DownloadVideoFormat,
    n_retries: u32,
    path_precheck: bool,
    #[cfg(feature = "audiotag")]
    audio_tag: bool,
    #[cfg(feature = "audiotag")]
    crop_cover: bool,
    client_types: Option<Vec<ClientType>>,
}

pub(crate) struct DownloaderInner {
    /// YT client
    pub(crate) rp: RustyPipe,
    /// HTTP client
    pub(crate) http: Client,
    /// Path to the ffmpeg binary
    pub(crate) ffmpeg: String,
    /// Global progress
    #[cfg(feature = "indicatif")]
    pub(crate) multi: Option<MultiProgress>,
    /// Progress style
    #[cfg(feature = "indicatif")]
    pub(crate) progress_style: ProgressStyle,
    /// Default stream filter
    pub(crate) filter: StreamFilter,
    /// Default video format
    pub(crate) video_format: DownloadVideoFormat,
    /// Number of retries in case of 403 errors and broken connections
    pub(crate) n_retries: u32,
    /// Check if destination path exists before player is fetched
    pub(crate) path_precheck: bool,
    /// Apply metadata to audio files
    #[cfg(feature = "audiotag")]
    pub(crate) audio_tag: bool,
    /// Crop YT thumbnails to ensure square album covers
    #[cfg(feature = "audiotag")]
    pub(crate) crop_cover: bool,
    /// Client types for fetching videos
    pub(crate) client_types: Option<Vec<ClientType>>,
    /// Destinations in use, without their extension
    pub(crate) active: ActivePaths,
}

impl Default for DownloaderBuilder {
    fn default() -> Self {
        Self {
            rp: None,
            ffmpeg: "ffmpeg".to_owned(),
            #[cfg(feature = "indicatif")]
            multi: None,
            #[cfg(feature = "indicatif")]
            progress_style: None,
            filter: StreamFilter::new(),
            video_format: DownloadVideoFormat::Mp4,
            n_retries: 3,
            path_precheck: false,
            #[cfg(feature = "audiotag")]
            audio_tag: false,
            #[cfg(feature = "audiotag")]
            crop_cover: false,
            client_types: None,
        }
    }
}

impl DownloaderBuilder {
    /// Create a new [`DownloaderBuilder`]
    ///
    /// This is the same as [`Downloader::builder`]
    pub fn new() -> Self {
        Self::default()
    }

    /// Use a custom [`RustyPipe`] client
    #[must_use]
    pub fn rustypipe(mut self, rp: &RustyPipe) -> Self {
        self.rp = Some(rp.clone());
        self
    }

    /// Set the path to ffmpeg, used to join video and audio files
    ///
    /// The default system-wide `ffmpeg` binary is used by default.
    #[must_use]
    pub fn ffmpeg<S: Into<String>>(mut self, ffmpeg: S) -> Self {
        self.ffmpeg = ffmpeg.into();
        self
    }

    /// Set the indicatif [`MultiProgress`] used to show download progress
    /// for all downloads
    #[cfg(feature = "indicatif")]
    #[cfg_attr(docsrs, doc(cfg(feature = "indicatif")))]
    #[must_use]
    pub fn multi_progress(mut self, progress: MultiProgress) -> Self {
        self.multi = Some(progress);
        self
    }

    /// Set the indicatif [`ProgressStyle`] for the progress bars displayed under `multi_progress`
    #[cfg(feature = "indicatif")]
    #[cfg_attr(docsrs, doc(cfg(feature = "indicatif")))]
    #[must_use]
    pub fn progress_style(mut self, style: ProgressStyle) -> Self {
        self.progress_style = Some(style);
        self
    }

    /// Set the default [`StreamFilter`] for all downloads.
    ///
    /// The filter can be overridden for individual download queries.
    #[must_use]
    pub fn stream_filter(mut self, filter: StreamFilter) -> Self {
        self.filter = filter;
        self
    }

    /// Set the [`DownloadVideoFormat`] of downloaded videos
    #[must_use]
    pub fn video_format(mut self, video_format: DownloadVideoFormat) -> Self {
        self.video_format = video_format;
        self
    }

    /// Set the number of retries in case a download fails with a 403 error or the
    /// connection breaks
    #[must_use]
    pub fn n_retries(mut self, n_retries: u32) -> Self {
        self.n_retries = n_retries;
        self
    }

    /// Enable path precheck
    ///
    /// The downloader will check if the destination path
    /// (predicted from the entity to download and the StreamFilter) exists and
    /// skips the download with [`DownloadError::Exists`](crate::DownloadError::Exists) without fetching any player data.
    ///
    /// This allows fast resumption of playlist downloads.
    #[must_use]
    pub fn path_precheck(mut self) -> Self {
        self.path_precheck = true;
        self
    }

    /// Enable audio tagging
    #[cfg(feature = "audiotag")]
    #[cfg_attr(docsrs, doc(cfg(feature = "audiotag")))]
    #[must_use]
    pub fn audio_tag(mut self) -> Self {
        self.audio_tag = true;
        self
    }

    /// Crop YouTube thumbnails to get square album covers
    #[cfg(feature = "audiotag")]
    #[cfg_attr(docsrs, doc(cfg(feature = "audiotag")))]
    #[must_use]
    pub fn crop_cover(mut self) -> Self {
        self.crop_cover = true;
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

    /// Create a new, configured [`Downloader`] instance
    ///
    /// # Panics
    ///
    /// Panics if the TLS backend of the HTTP client cannot be initialized. Use
    /// [`DownloaderBuilder::build_with_client`] to handle that error.
    #[must_use]
    pub fn build(self) -> Downloader {
        let client = http_client().build();
        self.build_with_client(client.expect("the TLS backend is available"))
    }

    /// Create a new, configured [`Downloader`] instance using a custom Reqwest [`Client`]
    #[must_use]
    pub fn build_with_client(self, http_client: Client) -> Downloader {
        Downloader {
            i: Arc::new(DownloaderInner {
                rp: self.rp.unwrap_or_default(),
                http: http_client,
                ffmpeg: self.ffmpeg,
                #[cfg(feature = "indicatif")]
                multi: self.multi,
                #[cfg(feature = "indicatif")]
                progress_style: self.progress_style.unwrap_or_else(default_progress_style),
                filter: self.filter,
                video_format: self.video_format,
                n_retries: self.n_retries,
                path_precheck: self.path_precheck,
                #[cfg(feature = "audiotag")]
                audio_tag: self.audio_tag,
                #[cfg(feature = "audiotag")]
                crop_cover: self.crop_cover,
                client_types: self.client_types,
                active: ActivePaths::default(),
            }),
        }
    }
}

/// Settings of the HTTP client for streams and cover images
fn http_client() -> ClientBuilder {
    Client::builder()
        .connect_timeout(NETWORK_TIMEOUT)
        // Not a limit for the whole request: a chunk takes longer on slow connections
        .read_timeout(NETWORK_TIMEOUT)
        // Would send the signed stream URL to the host of a redirect
        .referer(false)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() > REDIRECT_LIMIT {
                attempt.error("too many redirects")
            } else if util::is_public_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("redirect to an address that is not public")
            }
        }))
}

#[cfg(feature = "indicatif")]
fn default_progress_style() -> ProgressStyle {
    ProgressStyle::with_template("{msg}\n{spinner:.green} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, {eta})")
        .expect("the template is a valid constant")
        .progress_chars("#>-")
}

impl Default for Downloader {
    fn default() -> Self {
        DownloaderBuilder::new().build()
    }
}

impl Downloader {
    /// Create a new [`Downloader`] using the given [`RustyPipe`] instance
    pub fn new(rp: &RustyPipe) -> Self {
        DownloaderBuilder::new().rustypipe(rp).build()
    }

    /// Create a new [`DownloaderBuilder`]
    ///
    /// This is the same as [`DownloaderBuilder::new`]
    pub fn builder() -> DownloaderBuilder {
        DownloaderBuilder::default()
    }

    fn query(&self, video: DownloadVideo) -> DownloadQuery {
        DownloadQuery {
            dl: self.clone(),
            video,
            dest: DownloadDest::Default,
            #[cfg(feature = "indicatif")]
            progress: None,
            filter: None,
            video_format: None,
            client_types: None,
        }
    }

    /// Download a video with the given ID
    #[must_use]
    pub fn id<S: Into<String>>(&self, video_id: S) -> DownloadQuery {
        self.query(DownloadVideo {
            id: video_id.into(),
            ..Default::default()
        })
    }

    /// Download a video from a DownloadVideo object
    #[must_use]
    pub fn video(&self, video: DownloadVideo) -> DownloadQuery {
        self.query(video)
    }

    /// Download a video from a [`YtEntity`] object (e.g. playlist/channel video)
    ///
    /// Providing an entity has the advantage that the download path can be determined before the video
    /// is fetched, so already downloaded videos get skipped right away.
    #[must_use]
    pub fn entity(&self, video: &impl YtEntity) -> DownloadQuery {
        self.query(DownloadVideo::from_entity(video))
    }

    /// Download a video from a [`TrackItem`] (YouTube Music album/playlist item)
    ///
    /// Providing an entity has the advantage that the download path can be determined before the video
    /// is fetched, so already downloaded videos get skipped right away.
    ///
    /// If an album track is downloaded, this method will also add the track number to the downloaded file
    #[must_use]
    pub fn track(&self, track: &TrackItem) -> DownloadQuery {
        self.query(DownloadVideo::from_track(track))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{self, Receiver};
    use std::thread;

    use super::*;

    /// Serve a redirect to `/target` on a local port. Returns the URL and the heads of the
    /// requests.
    fn serve_redirect() -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let url = format!("http://{address}/stream?sig=secret");
        let (sender, requests) = mpsc::channel();
        thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                let head = BufReader::new(&connection)
                    .lines()
                    .map(|line| line.unwrap().to_ascii_lowercase())
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let answer = if head.starts_with("get /target ") {
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                } else {
                    "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /target\r\n\
                     Content-Length: 0\r\n\r\n"
                };
                connection.write_all(answer.as_bytes()).unwrap();
                sender.send(head).unwrap();
            }
        });
        (url, requests)
    }

    #[tokio::test]
    async fn no_redirect_to_local_address() {
        let (url, _requests) = serve_redirect();
        let client = http_client().build().unwrap();
        let error = client.get(url).send().await.unwrap_err();
        assert!(error.is_redirect(), "got {error:?}");
    }

    #[tokio::test]
    async fn redirect_does_not_name_signed_url() {
        let (url, requests) = serve_redirect();
        // The usual policy would not follow to the local test server
        let client = http_client().redirect(Policy::limited(3)).build().unwrap();
        client.get(url).send().await.unwrap();

        assert!(
            requests.recv().unwrap().contains("sig=secret"),
            "the first request has the signature"
        );
        let redirected = requests.recv().unwrap();
        assert!(!redirected.contains("secret"), "got {redirected}");
    }
}
