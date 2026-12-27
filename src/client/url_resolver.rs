use std::borrow::Cow;
use std::fmt::Debug;

use serde::Serialize;
use url::Url;

use crate::error::{Error, ExtractionError};
use crate::model::UrlTarget;
use crate::serializer::MapResult;
use crate::util;

use super::response;
use super::response::url_endpoint::NavigationEndpoint;
use super::{ClientType, MapRespCtx, MapResponse, RustyPipeQuery};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QResolveUrl {
    url: String,
}

impl RustyPipeQuery {
    /// Resolve the given YouTube URL and return its associated URL target.
    ///
    /// Note that the hostname of the URL is not checked, so this function also accepts URLs
    /// from alternative YouTube frontends like Piped or Invidious.
    ///
    /// The `resolve_albums` flag enables resolving YTM album URLs (e.g.
    /// `OLAK5uy_k0yFrZlFRgCf3rLPza-lkRmCrtLPbK9pE`) to their short album ids (`MPREb_GyH43gCvdM5`).
    ///
    /// # Examples
    /// ```no_run
    /// # use rustypipe::client::RustyPipe;
    /// # use rustypipe::model::UrlTarget;
    /// # let rp = RustyPipe::new();
    /// # tokio_test::block_on(async {
    /// // Channel
    /// assert_eq!(
    ///     rp.query().resolve_url("https://www.youtube.com/LinusTechTips", true).await.unwrap(),
    ///     UrlTarget::Channel {id: "UCXuqSBlHAE6Xw-yeJA0Tunw".to_owned()}
    /// );
    /// // Video
    /// assert_eq!(
    ///     rp.query().resolve_url("https://youtu.be/dQw4w9WgXcQ", true).await.unwrap(),
    ///     UrlTarget::Video {id: "dQw4w9WgXcQ".to_owned(), start_time: 0}
    /// );
    /// // Album
    /// // You can choose whether album URLs should be resolved to their album id or returned as playlists
    /// assert_eq!(
    ///     rp.query().resolve_url("https://music.youtube.com/playlist?list=OLAK5uy_k0yFrZlFRgCf3rLPza-lkRmCrtLPbK9pE", true).await.unwrap(),
    ///     UrlTarget::Album {id: "MPREb_GyH43gCvdM5".to_owned()}
    /// );
    /// assert_eq!(
    ///     rp.query().resolve_url("https://music.youtube.com/playlist?list=OLAK5uy_k0yFrZlFRgCf3rLPza-lkRmCrtLPbK9pE", false).await.unwrap(),
    ///     UrlTarget::Playlist {id: "OLAK5uy_k0yFrZlFRgCf3rLPza-lkRmCrtLPbK9pE".to_owned()}
    /// );
    /// # });
    /// ```
    #[tracing::instrument(skip(self), level = "error")]
    pub async fn resolve_url<S: AsRef<str> + Debug>(
        self,
        url: S,
        resolve_albums: bool,
    ) -> Result<UrlTarget, Error> {
        let (url, params) = util::url_to_params(url.as_ref())?;

        let mut is_shortlink = url.domain().and_then(|d| match d {
            "youtu.be" => Some(true),
            "youtube.com" => Some(false),
            _ => None,
        });
        let mut path_split = url
            .path_segments()
            .ok_or(Error::Other(Cow::Borrowed("invalid url: empty path")))?;

        let get_start_time = || {
            params
                .get("t")
                .and_then(|t| util::parse_start_time(t))
                .unwrap_or_default()
        };

        // Not asked of YouTube, whose answer would lack the start time
        if let Some(id) = video_id_in_path(&url) {
            return Ok(UrlTarget::Video {
                id: id.to_owned(),
                start_time: get_start_time(),
            });
        }

        let target = match path_split.next() {
            Some("watch") => {
                let id = params
                    .get("v")
                    .ok_or(Error::Other(Cow::Borrowed("invalid url: no video id")))?
                    .to_string();

                Ok(UrlTarget::Video {
                    id,
                    start_time: get_start_time(),
                })
            }
            Some("channel") => match path_split.next() {
                Some(id) => Ok(UrlTarget::Channel { id: id.to_owned() }),
                None => Err(Error::Other("invalid url: no channel id".into())),
            },
            Some("playlist") => {
                let id = params
                    .get("list")
                    .ok_or(Error::Other(Cow::Borrowed("invalid url: no playlist id")))?
                    .to_string();

                // YouTube Music album has to be resolved by the YTM API
                if resolve_albums && id.starts_with(util::PLAYLIST_ID_ALBUM_PREFIX) {
                    self._navigation_resolve_url(
                        &format!("/playlist?list={id}"),
                        ClientType::DesktopMusic,
                    )
                    .await
                } else {
                    Ok(UrlTarget::Playlist { id })
                }
            }
            // Album or channel
            Some("browse") => match path_split.next() {
                Some(id) => {
                    if util::CHANNEL_ID_REGEX.is_match(id) {
                        Ok(UrlTarget::Channel { id: id.to_owned() })
                    } else if util::ALBUM_ID_REGEX.is_match(id) {
                        Ok(UrlTarget::Album { id: id.to_owned() })
                    } else if let Some(channel_id) = discography_channel_id(id) {
                        Ok(UrlTarget::Channel {
                            id: channel_id.to_owned(),
                        })
                    } else {
                        Err(Error::Other("invalid url: invalid browse id".into()))
                    }
                }
                None => Err(Error::Other("invalid url: no browse id".into())),
            },
            // Channel vanity URL or youtu.be shortlink
            Some(mut id) => {
                if id == "c" || id == "user" {
                    id = path_split.next().unwrap_or(id);
                    is_shortlink = Some(false);
                }

                if id.is_empty() || id == "user" {
                    return Err(Error::Other(
                        "invalid url: no channel name / video id".into(),
                    ));
                }

                match is_shortlink {
                    Some(true) => {
                        // youtu.be shortlink (e.g. youtu.be/gHzuabZUd6c)
                        Ok(UrlTarget::Video {
                            id: id.to_owned(),
                            start_time: get_start_time(),
                        })
                    }
                    Some(false) => {
                        // Vanity URL (e.g. youtube.com/LinusTechTips) has to be resolved by the Innertube API
                        self._navigation_resolve_url(url.path(), ClientType::Desktop)
                            .await
                    }
                    None => {
                        // We dont have the original YT domain, so this can be both
                        // If there is a timestamp parameter, it has to be a video
                        // First check the innertube API if this is a channel vanity url
                        // If no channel is found and the identifier has the video ID format, assume it is a video
                        if !params.contains_key("t") && util::VANITY_PATH_REGEX.is_match(url.path())
                        {
                            match self
                                ._navigation_resolve_url(url.path(), ClientType::Desktop)
                                .await
                            {
                                Err(Error::Extraction(ExtractionError::NotFound { .. }))
                                    if util::VIDEO_ID_REGEX.is_match(id) =>
                                {
                                    Ok(UrlTarget::Video {
                                        id: id.to_owned(),
                                        start_time: get_start_time(),
                                    })
                                }
                                result => result,
                            }
                        } else if util::VIDEO_ID_REGEX.is_match(id) {
                            Ok(UrlTarget::Video {
                                id: id.to_owned(),
                                start_time: get_start_time(),
                            })
                        } else {
                            Err(Error::Other("invalid video / channel id".into()))
                        }
                    }
                }
            }
            None => Err(Error::Other("invalid url: empty path".into())),
        }?;

        target.validate()?;
        Ok(target)
    }

    /// Resolve an input string and return a YouTube URL target
    ///
    /// Accepted input strings include YouTube URLs (see [`RustyPipeQuery::resolve_url`]),
    /// Video/Channel/Playlist/Album IDs and channel handles / vanity IDs.
    ///
    /// The `resolve_albums` flag enables resolving YTM album URLs and IDs (e.g.
    /// `OLAK5uy_k0yFrZlFRgCf3rLPza-lkRmCrtLPbK9pE`) to their short album id (`MPREb_GyH43gCvdM5`).
    ///
    /// # Examples
    /// ```no_run
    /// # use rustypipe::client::RustyPipe;
    /// # use rustypipe::model::UrlTarget;
    /// # let rp = RustyPipe::new();
    /// # tokio_test::block_on(async {
    /// // Channel
    /// assert_eq!(
    ///     rp.query().resolve_string("LinusTechTips", true).await.unwrap(),
    ///     UrlTarget::Channel {id: "UCXuqSBlHAE6Xw-yeJA0Tunw".to_owned()}
    /// );
    /// // Playlist
    /// assert_eq!(
    ///     rp.query().resolve_string("PL4lEESSgxM_5O81EvKCmBIm_JT5Q7JeaI", true).await.unwrap(),
    ///     UrlTarget::Playlist {id: "PL4lEESSgxM_5O81EvKCmBIm_JT5Q7JeaI".to_owned()}
    /// );
    /// # });
    /// ```
    #[tracing::instrument(skip(self), level = "error")]
    pub async fn resolve_string<S: AsRef<str> + Debug>(
        self,
        s: S,
        resolve_albums: bool,
    ) -> Result<UrlTarget, Error> {
        let s = s.as_ref();

        // URL with protocol
        if s.starts_with("http://") || s.starts_with("https://") {
            self.resolve_url(s, resolve_albums).await
        }
        // URL without protocol
        else if is_url_without_protocol(s) {
            self.resolve_url(&format!("https://{s}"), resolve_albums)
                .await
        }
        // ID only
        else if util::VIDEO_ID_REGEX.is_match(s) {
            Ok(UrlTarget::Video {
                id: s.to_owned(),
                start_time: 0,
            })
        } else if util::CHANNEL_ID_REGEX.is_match(s) {
            Ok(UrlTarget::Channel { id: s.to_owned() })
        } else if util::PLAYLIST_ID_REGEX.is_match(s) || util::USER_PLAYLIST_IDS.contains(&s) {
            if resolve_albums && s.starts_with(util::PLAYLIST_ID_ALBUM_PREFIX) {
                self._navigation_resolve_url(
                    &format!("/playlist?list={s}"),
                    ClientType::DesktopMusic,
                )
                .await
            } else {
                Ok(UrlTarget::Playlist { id: s.to_owned() })
            }
        } else if util::ALBUM_ID_REGEX.is_match(s) {
            Ok(UrlTarget::Album { id: s.to_owned() })
        } else if let Some(channel_id) = discography_channel_id(s) {
            Ok(UrlTarget::Channel {
                id: channel_id.to_owned(),
            })
        }
        // Channel name only
        else if util::VANITY_PATH_REGEX.is_match(s) {
            self._navigation_resolve_url(
                &format!("/{}", s.trim_start_matches('/')),
                ClientType::Desktop,
            )
            .await
        } else {
            Err(Error::Other("invalid input string".into()))
        }
    }

    async fn _navigation_resolve_url(
        &self,
        url_path: &str,
        ctype: ClientType,
    ) -> Result<UrlTarget, Error> {
        let request_body = QResolveUrl {
            url: format!(
                "https://{}.youtube.com{}",
                match ctype {
                    ClientType::DesktopMusic => "music",
                    _ => "www",
                },
                url_path
            ),
        };

        self.execute_request::<response::ResolvedUrl, _, _>(
            ctype,
            "channel_id",
            &request_body.url,
            "navigation/resolve_url",
            &request_body,
        )
        .await
    }
}

/// Whether `s` is a URL that lacks its protocol, and not a handle with a dot such as
/// `/@some.handle` or `@some.handle/videos`
fn is_url_without_protocol(s: &str) -> bool {
    let is_handle = s.trim_start_matches('/').starts_with('@');
    s.contains('/') && s.contains('.') && !is_handle
}

/// The video ID of links such as `/shorts/<id>`, `/live/<id>` and `/embed/<id>`
fn video_id_in_path(url: &Url) -> Option<&str> {
    let mut segments = url.path_segments()?;
    if !matches!(segments.next()?, "shorts" | "live" | "embed" | "v") {
        return None;
    }
    segments
        .next()
        .filter(|id| util::VIDEO_ID_REGEX.is_match(id))
}

/// The target an answer names. Its ID ends up in URLs and file names, so it must
/// have the format of such IDs, like one from a link.
fn checked_target(target: UrlTarget) -> Result<MapResult<UrlTarget>, ExtractionError> {
    target
        .validate()
        .map_err(|e| ExtractionError::WrongResult(e.to_string()))?;
    Ok(MapResult {
        c: target,
        warnings: Vec::new(),
    })
}

/// The channel ID inside the browse ID of an artist's discography page
fn discography_channel_id(browse_id: &str) -> Option<&str> {
    browse_id
        .strip_prefix(util::ARTIST_DISCOGRAPHY_PREFIX)
        .filter(|channel_id| util::CHANNEL_ID_REGEX.is_match(channel_id))
}

impl MapResponse<UrlTarget> for response::ResolvedUrl {
    fn map_response(self, _ctx: &MapRespCtx<'_>) -> Result<MapResult<UrlTarget>, ExtractionError> {
        let pt = self.endpoint.page_type();
        // A clip URL (`/clip/<id>`) resolves to a
        // watch endpoint — the clipped video.
        if let NavigationEndpoint::Watch { watch_endpoint } = self.endpoint {
            return checked_target(UrlTarget::Video {
                id: watch_endpoint.video_id,
                start_time: watch_endpoint.start_time_seconds,
            });
        }
        if let NavigationEndpoint::Browse {
            browse_endpoint, ..
        } = self.endpoint
        {
            let target = pt
                .and_then(|pt| pt.to_url_target(browse_endpoint.browse_id))
                .ok_or(ExtractionError::InvalidData(Cow::Borrowed("No page type")))?;

            checked_target(target)
        } else {
            Err(ExtractionError::InvalidData(Cow::Borrowed("No browse ID")))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::client::RustyPipe;

    use super::*;

    fn map(endpoint: serde_json::Value) -> Result<UrlTarget, ExtractionError> {
        let answer: response::ResolvedUrl =
            serde_json::from_value(json!({ "endpoint": endpoint })).unwrap();
        answer
            .map_response(&MapRespCtx::test(""))
            .map(|mapped| mapped.c)
    }

    fn channel(id: &str) -> serde_json::Value {
        json!({
            "browseEndpoint": { "browseId": id },
            "commandMetadata": {
                "webCommandMetadata": { "webPageType": "WEB_PAGE_TYPE_CHANNEL" },
            },
        })
    }

    /// These links name their video, so no request is made
    #[tokio::test]
    async fn links_that_name_a_video() {
        let client = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .build()
            .unwrap();
        for (link, id, start_time) in [
            (
                "www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m",
                "dQw4w9WgXcQ",
                60,
            ),
            ("youtu.be/dQw4w9WgXcQ?t=60", "dQw4w9WgXcQ", 60),
            ("www.youtube.com/shorts/4rV-HcEqBCk", "4rV-HcEqBCk", 0),
            ("youtube.com/live/dQw4w9WgXcQ?t=60", "dQw4w9WgXcQ", 60),
            ("m.youtube.com/live/dQw4w9WgXcQ", "dQw4w9WgXcQ", 0),
            ("piped.example/embed/4rV-HcEqBCk", "4rV-HcEqBCk", 0),
        ] {
            let target = client.query().resolve_string(link, true).await.unwrap();
            let id = id.to_owned();
            assert_eq!(target, UrlTarget::Video { id, start_time }, "{link}");
        }
    }

    #[test]
    fn handles_with_a_dot_are_not_urls() {
        for handle in ["/@some.handle", "@some.handle/videos", "@some.handle"] {
            assert!(!is_url_without_protocol(handle), "{handle}");
        }
        for url in ["youtu.be/dQw4w9WgXcQ", "www.youtube.com/@some.handle"] {
            assert!(is_url_without_protocol(url), "{url}");
        }
    }

    /// The endpoint of a playlist as in `testfiles/search/playlists.json`
    #[test]
    fn playlists_of_the_desktop_site() {
        let endpoint = json!({
            "browseEndpoint": { "browseId": "VLPLDIoUOhQQPlVr3qepMVRsDe4T8vNQsvno" },
            "commandMetadata": {
                "webCommandMetadata": { "webPageType": "WEB_PAGE_TYPE_PLAYLIST" },
            },
        });
        let id = "PLDIoUOhQQPlVr3qepMVRsDe4T8vNQsvno".to_owned();
        let navigation: NavigationEndpoint = serde_json::from_value(endpoint.clone()).unwrap();
        assert_eq!(navigation.into_playlist_id().as_ref(), Some(&id));
        assert_eq!(map(endpoint).unwrap(), UrlTarget::Playlist { id });
    }

    #[test]
    fn answers_with_malformed_ids_are_refused() {
        let id = "UC2DjFE7Xf11URZqWBigcVOQ";
        assert_eq!(
            map(channel(id)).unwrap(),
            UrlTarget::Channel { id: id.to_owned() }
        );
        let id = "dQw4w9WgXcQ";
        assert_eq!(
            map(json!({ "watchEndpoint": { "videoId": id } })).unwrap(),
            UrlTarget::Video {
                id: id.to_owned(),
                start_time: 0
            }
        );

        for endpoint in [
            channel("../../UC2DjFE7Xf11URZqWBigcVOQ"),
            channel("UC2DjFE7Xf11URZqWBigcVOQ&user=x"),
            json!({ "watchEndpoint": { "videoId": "../dQw4w9WgXcQ" } }),
        ] {
            let error = map(endpoint).unwrap_err();
            assert!(
                matches!(error, ExtractionError::WrongResult(_)),
                "{error:?}"
            );
        }
    }
}
