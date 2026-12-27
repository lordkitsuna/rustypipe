use std::borrow::Cow;
use std::fmt;
use std::path::PathBuf;

use rustypipe::client::ClientType;

pub(crate) type Result<T> = core::result::Result<T, DownloadError>;

/// Error from the video downloader
///
/// The visitor data is left out of the `Debug` output.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum DownloadError {
    /// RustyPipe error
    #[error("{0}")]
    RustyPipe(#[from] rustypipe::error::Error),
    /// Error from the HTTP client
    ///
    /// The error holds no URL, since stream URLs are signed.
    #[error("http error: {0}")]
    Http(#[source] reqwest::Error),
    /// 403 error trying to download video
    #[error("YouTube returned 403 error to client {client_type:?}")]
    Forbidden {
        /// Client type used to fetch the failed stream
        client_type: ClientType,
        /// Visitor data used to fetch the failed stream
        visitor_data: Option<String>,
    },
    /// File IO error
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// FFmpeg returned an error
    #[error("FFmpeg error: {0}")]
    Ffmpeg(Cow<'static, str>),
    /// Error parsing ranges for progressive download
    #[error("Progressive download error: {0}")]
    Progressive(Cow<'static, str>),
    /// Video could not be downloaded because of invalid player data
    #[error("source error: {0}")]
    Source(Cow<'static, str>),
    /// Download target already exists or is being written by another download
    #[error("file {0} already exists")]
    Exists(PathBuf),
    #[cfg(feature = "audiotag")]
    /// Audio tagging error
    #[error("Audio tag error: {0}")]
    AudioTag(Cow<'static, str>),
    /// Other error
    #[error("error: {0}")]
    Other(Cow<'static, str>),
}

impl fmt::Debug for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RustyPipe(e) => f.debug_tuple("RustyPipe").field(e).finish(),
            Self::Http(e) => f.debug_tuple("Http").field(e).finish(),
            Self::Forbidden {
                client_type,
                visitor_data,
            } => {
                let visitor_data = visitor_data.as_ref().map(|_| "<redacted>");
                f.debug_struct("Forbidden")
                    .field("client_type", client_type)
                    .field("visitor_data", &visitor_data)
                    .finish()
            }
            Self::Io(e) => f.debug_tuple("Io").field(e).finish(),
            Self::Ffmpeg(e) => f.debug_tuple("Ffmpeg").field(e).finish(),
            Self::Progressive(e) => f.debug_tuple("Progressive").field(e).finish(),
            Self::Source(e) => f.debug_tuple("Source").field(e).finish(),
            Self::Exists(path) => f.debug_tuple("Exists").field(path).finish(),
            #[cfg(feature = "audiotag")]
            Self::AudioTag(e) => f.debug_tuple("AudioTag").field(e).finish(),
            Self::Other(e) => f.debug_tuple("Other").field(e).finish(),
        }
    }
}

impl DownloadError {
    /// Whether the connection failed, not the request: another attempt goes on with the
    /// partial file
    pub(crate) fn is_transient(&self) -> bool {
        match self {
            Self::Http(e) => {
                e.is_timeout() || e.is_connect() || e.is_request() || e.is_body() || e.is_decode()
            }
            _ => false,
        }
    }
}

impl From<reqwest::Error> for DownloadError {
    fn from(value: reqwest::Error) -> Self {
        Self::Http(value.without_url())
    }
}

#[cfg(feature = "audiotag")]
impl From<lofty::error::LoftyError> for DownloadError {
    fn from(value: lofty::error::LoftyError) -> Self {
        Self::AudioTag(value.to_string().into())
    }
}

#[cfg(feature = "audiotag")]
impl From<image::ImageError> for DownloadError {
    fn from(value: image::ImageError) -> Self {
        Self::AudioTag(value.to_string().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_visitor_data() {
        let error = DownloadError::Forbidden {
            client_type: ClientType::Desktop,
            visitor_data: Some("secret".to_owned()),
        };
        let text = format!("{error} {error:?}");
        assert!(!text.contains("secret"), "got {text}");
        assert!(text.contains("visitor_data: Some"), "got {text}");
    }

    #[tokio::test]
    async fn http_error_hides_signed_url() {
        // Nothing listens on port 1
        let error = reqwest::Client::new()
            .get("http://127.0.0.1:1/videoplayback?sig=secret")
            .send()
            .await
            .unwrap_err();
        assert!(error.url().is_some(), "the original error has the URL");

        let error = DownloadError::from(error);
        let text = format!("{error} {error:?}");
        assert!(!text.contains("secret"), "got {text}");
    }
}
