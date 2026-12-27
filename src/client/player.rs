use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Debug};
use std::future::Future;
use std::sync::Arc;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use time::{Duration, OffsetDateTime};
use url::Url;

use crate::deobfuscate::{DeobfData, Deobfuscator};
use crate::error::internal::DeobfError;
use crate::error::{AuthError, Error, ExtractionError, UnavailabilityReason};
use crate::model::traits::QualityOrd;
use crate::model::{
    AudioCodec, AudioFormat, AudioStream, AudioTrack, DrmLicense, DrmSystem, Frameset,
    PlaybackTracking, Subtitle, VideoCodec, VideoDetails, VideoFormat, VideoPlayer,
    VideoPlayerDetails, VideoPlayerDrm, VideoStream, WatchLink,
};
use crate::util;

use super::response;
use super::response::player::{self, Format, GetWatch, PlayabilityStatus, Secret};
use super::{
    ClientType, MapRespCtx, MapRespOptions, MapResponse, MapResult, PoToken, RustyPipeQuery,
    WebPage,
};

/// Get the player from the first of `clients` that has one.
///
/// Requests are signed in if `auth` is true. If it is not set, they are once YouTube
/// asks for a login; clients that were already asked are then asked again.
async fn first_player<T, F: Future<Output = Result<T, Error>>>(
    clients: &[ClientType],
    auth: Option<bool>,
    has_login: impl Fn(ClientType) -> bool,
    fetch: impl Fn(ClientType, bool) -> F,
) -> Result<T, Error> {
    let mut signed_in = auth == Some(true);
    let mut tried = HashSet::new();
    let mut last_e = None;

    while let Some(client) = clients
        .iter()
        .copied()
        .find(|c| !tried.contains(&(*c, signed_in)) && (!signed_in || has_login(*c)))
    {
        tried.insert((client, signed_in));
        match fetch(client, signed_in).await {
            Err(Error::Extraction(e)) => {
                if e.use_login() && auth.is_none() && !signed_in {
                    if !clients.iter().any(|c| has_login(*c)) {
                        return Err(Error::Extraction(e));
                    }
                    signed_in = true;
                } else if !e.switch_client() {
                    return Err(Error::Extraction(e));
                }
                tracing::warn!("error fetching player with {client:?} client: {e}");
                last_e = Some(Error::Extraction(e));
            }
            res => return res,
        }
    }
    // The clients were not asked: none of them has a login, or there are none
    Err(last_e.unwrap_or_else(|| {
        if clients.is_empty() {
            Error::Other("no clients".into())
        } else {
            Error::Auth(AuthError::NoLogin)
        }
    }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QPlayer<'a> {
    /// YouTube video ID
    video_id: &'a str,
    /// Website playback context
    #[serde(skip_serializing_if = "Option::is_none")]
    playback_context: Option<QPlaybackContext<'a>>,
    /// Probably refers to allowing sensitive content, too
    racy_check_ok: bool,
    /// Set to true to allow extraction of streams with sensitive content
    content_check_ok: bool,
    /// Botguard data
    #[serde(skip_serializing_if = "Option::is_none")]
    service_integrity_dimensions: Option<ServiceIntegrity>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QPlaybackContext<'a> {
    content_playback_context: QContentPlaybackContext<'a>,
    /// The browser's (desktop WEB only)
    #[serde(skip_serializing_if = "Option::is_none")]
    device_playback_capabilities: Option<QDevicePlaybackCapabilities>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QContentPlaybackContext<'a> {
    /// The watch page's path (desktop WEB only, as the browser sends it)
    #[serde(skip_serializing_if = "Option::is_none")]
    current_url: Option<&'a str>,
    #[serde(flatten)]
    page: Option<QWatchPageState>,
    /// Signature timestamp extracted from player.js
    signature_timestamp: SignatureTimestamp<'a>,
    #[serde(flatten)]
    autoplay: Option<QAutoplayState>,
    /// Referer URL from website
    referer: String,
    #[serde(flatten)]
    activity: Option<QActivityState>,
}

/// The browser sends the timestamp as a number, the other clients as text.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum SignatureTimestamp<'a> {
    Number(u64),
    Text(&'a str),
}

/// The browser's watch-page state before `signatureTimestamp`
/// (capture 2026-12-24, the same on all 13 player requests).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchPageState {
    vis: u8,
    splay: bool,
    auto_captions_default_on: bool,
    autonav_state: &'static str,
    html5_preference: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QAutoplayState {
    autoplay: bool,
    autonav: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QActivityState {
    lact_milliseconds: &'static str,
    watch_ambient_mode_context: QWatchAmbientMode,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchAmbientMode {
    watch_ambient_mode_enabled: bool,
}

/// The browser's `get_watch` body (capture 2026-12-27): the player and
/// watch-next requests in one call.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QGetWatch<'a> {
    player_request: QWatchPlayer<'a>,
    watch_next_request: QWatchNext<'a>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchPlayer<'a> {
    video_id: &'a str,
    /// The clicked link's `playerParams`
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a str>,
    playback_context: QWatchPlaybackContext<'a>,
    racy_check_ok: bool,
    content_check_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_integrity_dimensions: Option<ServiceIntegrity>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchPlaybackContext<'a> {
    content_playback_context: QWatchContentContext<'a>,
    device_playback_capabilities: QDevicePlaybackCapabilities,
}

/// The browser's fields in its order (capture 2026-12-27, all 4 requests).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchContentContext<'a> {
    current_url: &'a str,
    vis: u8,
    splay: bool,
    auto_captions_default_on: bool,
    autonav_state: &'static str,
    html5_preference: &'static str,
    signature_timestamp: SignatureTimestamp<'a>,
    referer: &'a str,
    lact_milliseconds: &'static str,
    watch_ambient_mode_context: QShownAmbientMode,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QShownAmbientMode {
    has_shown_ambient_mode: bool,
    watch_ambient_mode_enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchNext<'a> {
    video_id: &'a str,
    racy_check_ok: bool,
    content_check_ok: bool,
    autonav_state: &'static str,
    playback_context: QWatchNextPlayback,
    captions_requested: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QWatchNextPlayback {
    vis: u8,
    lact_milliseconds: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QDevicePlaybackCapabilities {
    supports_vp9_encoding: bool,
    support_xhr: bool,
}

/// Not `Debug`: it carries the DRM session and license request
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QDrmLicense<'a> {
    drm_system: &'a str,
    video_id: &'a str,
    cpn: &'a str,
    session_id: &'a str,
    license_request: &'a str,
    drm_params: &'a str,
    drm_video_feature: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ServiceIntegrity {
    po_token: String,
}

impl fmt::Debug for ServiceIntegrity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServiceIntegrity(<redacted>)")
    }
}

#[derive(Default)]
struct PlayerPoToken {
    visitor_data: Option<String>,
    session_po_token: Option<PoToken>,
    content_po_token: Option<ServiceIntegrity>,
}

impl RustyPipeQuery {
    /// Get YouTube player data (video/audio streams + basic metadata)
    pub async fn player<S: AsRef<str> + Debug>(&self, video_id: S) -> Result<VideoPlayer, Error> {
        self.player_from_clients(video_id, self.player_client_order())
            .await
    }

    /// Get YouTube player data (video/audio streams + basic metadata) using a list of clients.
    ///
    /// The clients are used in the given order. If a client cannot fetch the requested video,
    /// an attempt is made with the next one.
    pub async fn player_from_clients<S: AsRef<str> + Debug>(
        &self,
        video_id: S,
        clients: &[ClientType],
    ) -> Result<VideoPlayer, Error> {
        let video_id = video_id.as_ref();
        first_player(
            clients,
            self.opts.auth,
            |client| self.auth_enabled(client),
            |client, signed_in| {
                let query = if signed_in {
                    self.clone().authenticated()
                } else {
                    self.clone()
                };
                async move { query.player_from_client(video_id, client).await }
            },
        )
        .await
    }

    async fn get_player_po_token(&self, video_id: &str) -> Result<PlayerPoToken, Error> {
        if let Some(bg) = &self.client.inner.botguard {
            let (ident, visitor_data) = if self.opts.auth == Some(true) {
                (self.auth_datasync_id()?, None)
            } else {
                let visitor_data = self.get_visitor_data(false).await?;
                (visitor_data.to_owned(), Some(visitor_data))
            };

            if bg.po_token_cache {
                let session_token = self.get_session_po_token(&ident).await?;
                Ok(PlayerPoToken {
                    visitor_data,
                    session_po_token: Some(session_token),
                    content_po_token: None,
                })
            } else {
                let (po_tokens, valid_until) = self.get_po_tokens(&[video_id, &ident]).await?;
                let [po_token, session_po_token] =
                    <[String; 2]>::try_from(po_tokens).map_err(|_| {
                        ExtractionError::Botguard("wrong number of tokens returned".into())
                    })?;
                Ok(PlayerPoToken {
                    visitor_data,
                    session_po_token: Some(PoToken {
                        po_token: session_po_token,
                        valid_until,
                    }),
                    content_po_token: Some(ServiceIntegrity { po_token }),
                })
            }
        } else {
            Ok(PlayerPoToken::default())
        }
    }

    /// Get YouTube player data (video/audio streams + basic metadata) using the specified client
    #[tracing::instrument(skip(self), level = "error")]
    pub async fn player_from_client<S: AsRef<str> + Debug>(
        &self,
        video_id: S,
        client_type: ClientType,
    ) -> Result<VideoPlayer, Error> {
        if self.opts.auth == Some(true) {
            tracing::info!("fetching {client_type:?} player with login");
        } else {
            tracing::debug!("fetching {client_type:?} player");
        }
        let video_id = video_id.as_ref();

        let (deobf, player_po) = tokio::try_join!(
            async {
                if client_type.needs_deobf() {
                    Ok::<_, Error>(Some(self.client.get_deobf_data().await?))
                } else {
                    Ok(None)
                }
            },
            async {
                if client_type.needs_po_token() {
                    self.get_player_po_token(video_id).await
                } else {
                    Ok(PlayerPoToken::default())
                }
            }
        )?;
        if let Some(deobf) = &deobf {
            prepare_solver(deobf).await;
        }

        let page = format!("/watch?v={video_id}");
        let browser = client_type == ClientType::Desktop;
        let playback_context = deobf.as_ref().map(|deobf| {
            if browser {
                QPlaybackContext {
                    content_playback_context: QContentPlaybackContext {
                        current_url: Some(&page),
                        page: Some(QWatchPageState {
                            vis: 5,
                            splay: false,
                            auto_captions_default_on: false,
                            autonav_state: "STATE_NONE",
                            html5_preference: "HTML5_PREF_WANTS",
                        }),
                        signature_timestamp: deobf.sts.parse().map_or(
                            SignatureTimestamp::Text(&deobf.sts),
                            SignatureTimestamp::Number,
                        ),
                        autoplay: Some(QAutoplayState {
                            autoplay: true,
                            autonav: true,
                        }),
                        referer: "https://www.youtube.com/".to_owned(),
                        activity: Some(QActivityState {
                            lact_milliseconds: "-1",
                            watch_ambient_mode_context: QWatchAmbientMode {
                                watch_ambient_mode_enabled: true,
                            },
                        }),
                    },
                    device_playback_capabilities: Some(QDevicePlaybackCapabilities {
                        supports_vp9_encoding: true,
                        support_xhr: true,
                    }),
                }
            } else {
                QPlaybackContext {
                    content_playback_context: QContentPlaybackContext {
                        current_url: None,
                        page: None,
                        signature_timestamp: SignatureTimestamp::Text(&deobf.sts),
                        autoplay: None,
                        referer: format!("https://www.youtube.com/watch?v={video_id}"),
                        activity: None,
                    },
                    device_playback_capabilities: None,
                }
            }
        });

        let request_body = QPlayer {
            video_id,
            playback_context,
            racy_check_ok: true,
            content_check_ok: true,
            service_integrity_dimensions: player_po.content_po_token,
        };

        self.execute_request_ctx::<response::Player, _, _>(
            client_type,
            "player",
            video_id,
            "player",
            &request_body,
            MapRespOptions {
                visitor_data: player_po.visitor_data.as_deref(),
                deobf: deobf.as_ref(),
                unlocalized: true,
                session_po_token: player_po.session_po_token,
                page: WebPage {
                    path: browser.then_some(page.as_str()),
                    client_screen: browser.then_some("WATCH"),
                    click_tracking_params: None,
                },
                ..Default::default()
            },
        )
        .await
    }

    /// The player and watch-next data of a video in one desktop WEB
    /// `get_watch` request, as the browser fetches a video it navigates to
    /// (it never calls `player` for watching).
    ///
    /// `racyCheckOk`/`contentCheckOk` are sent `true` (the browser's
    /// values after the viewer confirmed a content warning), so such videos
    /// play instead of answering the warning.
    pub async fn get_watch<S: AsRef<str> + Debug>(
        &self,
        video_id: S,
    ) -> Result<(VideoPlayer, VideoDetails), Error> {
        self.get_watch_from_link(video_id, &WatchLink::default())
            .await
    }

    /// [`get_watch`](Self::get_watch) for a video that was opened by clicking
    /// `link` ([`VideoItem::watch_link`](crate::model::VideoItem::watch_link))
    ///
    /// The browser sends the link's `playerParams` as `playerRequest.params` and
    /// its `clickTrackingParams` in the context (captures 2026-12-24 and
    /// 2026-12-27). The link must come from an answer to the same login.
    pub async fn get_watch_from_link<S: AsRef<str> + Debug>(
        &self,
        video_id: S,
        link: &WatchLink,
    ) -> Result<(VideoPlayer, VideoDetails), Error> {
        let video_id = video_id.as_ref();
        let client_type = ClientType::Desktop;
        let (deobf, player_po) = tokio::try_join!(self.client.get_deobf_data(), async {
            if client_type.needs_po_token() {
                self.get_player_po_token(video_id).await
            } else {
                Ok(PlayerPoToken::default())
            }
        })?;
        prepare_solver(&deobf).await;
        let page = format!("/watch?v={video_id}");
        let request_body = get_watch_body(
            video_id,
            &page,
            &deobf.sts,
            link.player_params.as_deref(),
            player_po.content_po_token,
        );
        self.execute_request_ctx::<GetWatch, _, _>(
            client_type,
            "get_watch",
            video_id,
            "get_watch",
            &request_body,
            MapRespOptions {
                visitor_data: player_po.visitor_data.as_deref(),
                deobf: Some(&deobf),
                unlocalized: true,
                session_po_token: player_po.session_po_token,
                page: WebPage {
                    path: Some(page.as_str()),
                    client_screen: None,
                    click_tracking_params: link.click_tracking_params.as_deref(),
                },
                ..Default::default()
            },
        )
        .await
    }

    /// Get the default order of client types when fetching player data
    ///
    /// The order may change in the future in case YouTube applies changes to their
    /// platform that disable a client or make it less reliable.
    pub fn player_client_order(&self) -> &'static [ClientType] {
        if self.client.inner.botguard.is_some() {
            &[ClientType::Desktop, ClientType::Ios, ClientType::Tv]
        } else {
            &[ClientType::Ios, ClientType::Tv]
        }
    }

    /// Get a license to play back DRM protected videos
    ///
    /// Requires authentication (either via OAuth or cookies).
    #[tracing::instrument(skip(self, session_id, drm_params, license_request), level = "error")]
    pub async fn drm_license(
        &self,
        video_id: &str,
        drm_system: DrmSystem,
        session_id: &str,
        drm_params: &str,
        license_request: &[u8],
    ) -> Result<DrmLicense, Error> {
        let client_type = self
            .auth_enabled_client(&[ClientType::Desktop, ClientType::Tv])
            .ok_or(Error::Auth(AuthError::NoLogin))?;
        let request_body = QDrmLicense {
            drm_system: drm_system.req_param(),
            video_id,
            cpn: &util::generate_content_playback_nonce(),
            session_id,
            license_request: &data_encoding::BASE64.encode(license_request),
            drm_params,
            drm_video_feature: "DRM_VIDEO_FEATURE_SDR",
        };

        self.clone()
            .authenticated()
            .execute_request::<response::DrmLicense, _, _>(
                client_type,
                "drm_license",
                video_id,
                "player/get_drm_license",
                &request_body,
            )
            .await
    }
}

/// Evaluate the player JavaScript before the answer is mapped, because mapping
/// runs on the async threads
async fn prepare_solver(deobf: &DeobfData) {
    if let Err(e) = Deobfuscator::prepare_shared(deobf).await {
        // Not returned: mapping tries again and returns the error if the answer
        // needs the solver.
        tracing::warn!("could not prepare the deobfuscator: {e}");
    }
}

impl MapResponse<VideoPlayer> for response::Player {
    fn map_response(self, ctx: &MapRespCtx<'_>) -> Result<MapResult<VideoPlayer>, ExtractionError> {
        let mut warnings = vec![];

        let is_live = check_playability(self.playability_status)?;

        let streaming_data =
            self.streaming_data
                .ok_or(ExtractionError::InvalidData(Cow::Borrowed(
                    "no streaming data",
                )))?;
        let mut server_abr_streaming_url = streaming_data
            .server_abr_streaming_url
            .map(Secret::into_inner);
        let video_playback_ustreamer_config = self
            .player_config
            .media_common_config
            .as_ref()
            .and_then(|c| c.media_ustreamer_request_config.as_ref())
            .and_then(|c| c.video_playback_ustreamer_config.clone())
            .map(Secret::into_inner);
        let playback_tracking = self.playback_tracking.as_ref().and_then(|tracking| {
            Some(PlaybackTracking {
                playback_url: tracking
                    .videostats_playback_url
                    .as_ref()?
                    .base_url
                    .clone()
                    .into_inner(),
                watchtime_url: tracking
                    .videostats_watchtime_url
                    .as_ref()?
                    .base_url
                    .clone()
                    .into_inner(),
                cpn: util::generate_content_playback_nonce(),
            })
        });
        let video_details =
            self.video_details
                .ok_or(ExtractionError::InvalidData(Cow::Borrowed(
                    "no video details",
                )))?;

        if video_details.video_id != ctx.id {
            return Err(ExtractionError::WrongResult(format!(
                "video id {}, expected {}",
                video_details.video_id, ctx.id
            )));
        }
        // Sometimes YouTube Desktop does not output any URLs for adaptive streams.
        // Since this is currently rare, it is best to retry the request in this case.
        // Web-family clients are SABR-only now (no per-format
        // URLs, only `serverAbrStreamingUrl`); that response is complete, not an error.
        if !is_live
            && server_abr_streaming_url.is_none()
            && !streaming_data.adaptive_formats.c.is_empty()
            && streaming_data
                .adaptive_formats
                .c
                .iter()
                .all(|f| f.url.is_none() && f.signature_cipher.is_none())
        {
            return Err(ExtractionError::Unavailable {
                reason: UnavailabilityReason::TryAgain,
                msg: "no adaptive stream URLs".to_owned(),
            });
        }

        let video_info = VideoPlayerDetails {
            id: video_details.video_id,
            name: video_details.title,
            description: video_details.short_description,
            duration: video_details.length_seconds,
            thumbnail: video_details.thumbnail.into(),
            channel_id: video_details.channel_id,
            channel_name: video_details.author,
            view_count: video_details.view_count,
            keywords: video_details.keywords,
            is_live,
            is_live_content: video_details.is_live_content,
        };

        let streams = if !is_live {
            let mut mapper = StreamsMapper::new(
                ctx.deobf,
                ctx.session_po_token.as_ref().map(|t| t.po_token.as_str()),
            )?;
            // A SABR-only response keeps its URL-less
            // formats (their metadata drives the SABR session).
            mapper.sabr_only = server_abr_streaming_url.is_some();
            mapper.map_streams(streaming_data.formats);
            mapper.map_streams(streaming_data.adaptive_formats);
            // The SABR URL's `n` needs the same transform
            // as a format URL's (web-family clients), or googlevideo answers 403.
            if let Some(url) = server_abr_streaming_url.take() {
                server_abr_streaming_url = Some(mapper.map_sabr_url(url)?);
            }
            let mut res = mapper.output()?;
            warnings.append(&mut res.warnings);
            res.c
        } else {
            Streams::default()
        };

        let subtitles = self.captions.map_or(Vec::new(), |captions| {
            captions
                .player_captions_tracklist_renderer
                .caption_tracks
                .into_iter()
                .map(|c| {
                    let lang_auto = c.name.strip_suffix(" (auto-generated)");
                    Subtitle {
                        url: c.base_url.into_inner(),
                        lang: c.language_code,
                        lang_name: lang_auto.unwrap_or(&c.name).to_owned(),
                        auto_generated: lang_auto.is_some(),
                    }
                })
                .collect()
        });

        let preview_frames = self
            .storyboards
            .and_then(|sb| map_storyboards(&sb.player_storyboard_spec_renderer.spec))
            .unwrap_or_default();

        let drm = streaming_data
            .drm_params
            .zip(self.heartbeat_params.drm_session_id)
            .map(|(drm_params, drm_session_id)| VideoPlayerDrm {
                widevine_service_cert: self
                    .player_config
                    .web_drm_config
                    .and_then(|c| c.widevine_service_cert)
                    .and_then(|c| data_encoding::BASE64URL.decode(c.as_bytes()).ok()),
                drm_params: drm_params.into_inner(),
                authorized_track_types: streaming_data
                    .initial_authorized_drm_track_types
                    .into_iter()
                    .map(|t| t.into())
                    .collect(),
                drm_session_id: drm_session_id.into_inner(),
            });

        let mut valid_until =
            OffsetDateTime::now_utc() + Duration::seconds(streaming_data.expires_in_seconds.into());
        if let Some(pot) = &ctx.session_po_token {
            valid_until = valid_until.min(pot.valid_until);
        }

        Ok(MapResult {
            c: VideoPlayer {
                details: video_info,
                video_streams: streams.video_streams,
                video_only_streams: streams.video_only_streams,
                audio_streams: streams.audio_streams,
                subtitles,
                expires_in_seconds: streaming_data.expires_in_seconds,
                valid_until,
                hls_manifest_url: streaming_data.hls_manifest_url.map(Secret::into_inner),
                dash_manifest_url: streaming_data.dash_manifest_url.map(Secret::into_inner),
                preview_frames,
                drm,
                client_type: ctx.client_type,
                visitor_data: self
                    .response_context
                    .visitor_data
                    .or_else(|| ctx.visitor_data.map(str::to_owned)),
                server_abr_streaming_url,
                video_playback_ustreamer_config,
                playback_tracking,
            },
            warnings,
        })
    }
}

/// Return an error if the video cannot be played, otherwise whether it is live
fn check_playability(status: PlayabilityStatus) -> Result<bool, ExtractionError> {
    match status {
        PlayabilityStatus::Ok { live_streamability } => Ok(live_streamability.is_some()),
        PlayabilityStatus::Unplayable {
            reason,
            error_screen,
        } => {
            let mut msg = reason;
            if let Some(error_screen) = error_screen.player_error_message_renderer {
                msg.push_str(" - ");
                msg.push_str(&error_screen.subreason);
            }

            let reason = if error_screen.player_captcha_view_model.is_some() {
                UnavailabilityReason::Captcha
            } else {
                msg.split_whitespace()
                    .find_map(|word| match word {
                        "payment" => Some(UnavailabilityReason::Paid),
                        "Premium" => Some(UnavailabilityReason::Premium),
                        "members-only" => Some(UnavailabilityReason::MembersOnly),
                        "country" => Some(UnavailabilityReason::Geoblocked),
                        // "The page needs to be reloaded.": the answer to most requests of
                        // the TV client without a login (December 2026)
                        "version" | "websites" | "reloaded." => {
                            Some(UnavailabilityReason::UnsupportedClient)
                        }
                        "bot" => Some(UnavailabilityReason::IpBan),
                        "VPN/Proxy" => Some(UnavailabilityReason::VpnBan),
                        "later." => Some(UnavailabilityReason::TryAgain),
                        _ => None,
                    })
                    .unwrap_or_default()
            };
            Err(ExtractionError::Unavailable { reason, msg })
        }
        PlayabilityStatus::LoginRequired { reason, messages } => {
            let mut msg = reason;
            for m in &messages {
                if !msg.is_empty() {
                    msg.push(' ');
                }
                msg.push_str(m);
            }

            // reason (age restriction): "Sign in to confirm your age"
            // or: "This video may be inappropriate for some users."
            // reason (private): "This video is private"
            let reason = msg
                .split_whitespace()
                .find_map(|word| match word {
                    "age" | "inappropriate" => Some(UnavailabilityReason::AgeRestricted),
                    "private" => Some(UnavailabilityReason::Private),
                    "bot" => Some(UnavailabilityReason::IpBan),
                    _ => None,
                })
                .unwrap_or_default();
            Err(ExtractionError::Unavailable { reason, msg })
        }
        PlayabilityStatus::LiveStreamOffline { reason } => Err(ExtractionError::Unavailable {
            reason: UnavailabilityReason::OfflineLivestream,
            msg: reason,
        }),
        PlayabilityStatus::Error { reason } => {
            // reason (censored): "This video has been removed for violating YouTube's policy on hate speech. Learn more about combating hate speech in your country."
            // reason: "This video is unavailable"
            Err(ExtractionError::Unavailable {
                reason: UnavailabilityReason::Deleted,
                msg: reason,
            })
        }
    }
}

/// Map a storyboard specification: the URL template and the framesets,
/// separated by `|`
fn map_storyboards(spec: &str) -> Option<Vec<Frameset>> {
    let mut spec_parts = spec.split('|');
    let url_tmpl = spec_parts.next()?;

    Some(
        spec_parts
            .enumerate()
            .filter_map(|(i, frameset_spec)| map_frameset(url_tmpl, i, frameset_spec))
            .collect(),
    )
}

/// Map one frameset, e.g. `160#90#131#5#5#2000#M$M#rs$AOn4CLCV3TJ2Nty5fbw2r-Lqg4VDOZcVvQ`
fn map_frameset(url_tmpl: &str, i: usize, frameset_spec: &str) -> Option<Frameset> {
    let mut parts = frameset_spec.split('#');

    let frame_width = parts.next()?.parse().ok()?;
    let frame_height = parts.next()?.parse().ok()?;
    let total_count = parts.next()?.parse().ok()?;
    let frames_per_page_x: u32 = parts.next()?.parse().ok()?;
    let frames_per_page_y: u32 = parts.next()?.parse().ok()?;
    let frames_per_page = frames_per_page_x
        .checked_mul(frames_per_page_y)
        .filter(|frames| *frames > 0)?;
    let duration_per_frame = parts.next()?.parse().ok()?;

    let n = parts.next()?;
    let sigh = parts.next()?;

    let url_template = url_tmpl.replace("$L", &i.to_string()).replace("$N", n) + "&sigh=" + sigh;

    let page_count = util::div_ceil(total_count, frames_per_page);

    Some(Frameset {
        url_template,
        frame_width,
        frame_height,
        page_count,
        total_count,
        duration_per_frame,
        frames_per_page_x,
        frames_per_page_y,
    })
}

/// The page a `get_watch` request states it was clicked on: the home page, which
/// the desktop request's `Referer` header names too
const GET_WATCH_REFERER: &str = "https://www.youtube.com/";

/// The browser's `get_watch` body for `video_id`
fn get_watch_body<'a>(
    video_id: &'a str,
    page: &'a str,
    sts: &'a str,
    params: Option<&'a str>,
    po_token: Option<ServiceIntegrity>,
) -> QGetWatch<'a> {
    QGetWatch {
        player_request: QWatchPlayer {
            video_id,
            params,
            playback_context: QWatchPlaybackContext {
                content_playback_context: QWatchContentContext {
                    current_url: page,
                    vis: 0,
                    splay: false,
                    auto_captions_default_on: false,
                    autonav_state: "STATE_NONE",
                    html5_preference: "HTML5_PREF_WANTS",
                    signature_timestamp: sts
                        .parse()
                        .map_or(SignatureTimestamp::Text(sts), SignatureTimestamp::Number),
                    // The page the click came from, as in the `Referer` header
                    referer: GET_WATCH_REFERER,
                    lact_milliseconds: "-1",
                    watch_ambient_mode_context: QShownAmbientMode {
                        has_shown_ambient_mode: true,
                        watch_ambient_mode_enabled: true,
                    },
                },
                device_playback_capabilities: QDevicePlaybackCapabilities {
                    supports_vp9_encoding: true,
                    support_xhr: true,
                },
            },
            racy_check_ok: true,
            content_check_ok: true,
            service_integrity_dimensions: po_token,
        },
        watch_next_request: QWatchNext {
            video_id,
            racy_check_ok: true,
            content_check_ok: true,
            autonav_state: "STATE_NONE",
            playback_context: QWatchNextPlayback {
                vis: 0,
                lact_milliseconds: "-1",
            },
            captions_requested: false,
        },
    }
}

/// The `get_watch` body Renard sends for `video_id`, as JSON text in
/// field order, with `signature_timestamp` and no PO token: for checking
/// its layout against a browser capture. Never sent as is
/// (the request adds the context and the token).
pub fn get_watch_request_layout(video_id: &str, signature_timestamp: &str) -> String {
    let page = format!("/watch?v={video_id}");
    serde_json::to_string(&get_watch_body(
        video_id,
        &page,
        signature_timestamp,
        None,
        None,
    ))
    .unwrap_or_default()
}

impl MapResponse<(VideoPlayer, VideoDetails)> for GetWatch {
    fn map_response(
        self,
        ctx: &MapRespCtx<'_>,
    ) -> Result<MapResult<(VideoPlayer, VideoDetails)>, ExtractionError> {
        let mut player = None;
        let mut details = None;
        for part in self.parts {
            if let Some(response) = part.player_response {
                player = Some(response);
            }
            if let Some(response) = part.watch_next_response {
                details = Some(response);
            }
        }
        let player = player.ok_or(ExtractionError::InvalidData(Cow::Borrowed(
            "get_watch: no player response",
        )))?;
        let details = details.ok_or(ExtractionError::InvalidData(Cow::Borrowed(
            "get_watch: no watch-next response",
        )))?;
        let player = player.map_response(ctx)?;
        let details = details.map_response(ctx)?;
        let mut warnings = player.warnings;
        warnings.extend(details.warnings);
        Ok(MapResult {
            c: (player.c, details.c),
            warnings,
        })
    }
}

struct StreamsMapper<'a> {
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
    /// The response streams over SABR only: a format without `url` and
    /// `signatureCipher` maps with an empty URL instead of failing
    sabr_only: bool,
}

#[derive(Default)]
struct Streams {
    video_streams: Vec<VideoStream>,
    video_only_streams: Vec<VideoStream>,
    audio_streams: Vec<AudioStream>,
}

impl<'a> StreamsMapper<'a> {
    fn new(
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
            sabr_only: false,
        })
    }

    fn map_streams(&mut self, mut streams: MapResult<Vec<Format>>) {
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
                (false, false) => self
                    .warnings
                    .push(format!("invalid stream: itag {}", f.itag)),
            }
        }
    }

    fn output(mut self) -> Result<MapResult<Streams>, ExtractionError> {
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

    fn deobf(&self) -> Result<&Deobfuscator, DeobfError> {
        self.deobf
            .as_deref()
            .ok_or(DeobfError::Other("no deobfuscator".into()))
    }

    fn cipher_to_url_params(
        &self,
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

        let deobf_sig = self.deobf()?.deobfuscate_sig(sig)?;
        url_params.insert(sp.to_string(), deobf_sig);

        Ok((url_base, url_params))
    }

    /// Apply the `n` transform to the `serverAbrStreamingUrl`. Without
    /// deobfuscation data (IOS/TV) the URL is unchanged.
    fn map_sabr_url(&mut self, url: String) -> Result<String, DeobfError> {
        if self.deobf.is_none() {
            return Ok(url);
        }
        let (url_base, mut url_params) =
            util::url_to_params(&url).or(Err(DeobfError::Extraction("sabr url params")))?;
        if !url_params.contains_key("n") {
            return Ok(url);
        }
        self.deobf_nsig(&mut url_params)?;
        Url::parse_with_params(url_base.as_str(), url_params.iter())
            .map(|url| url.to_string())
            .map_err(|_| DeobfError::Other("could not combine the SABR url".into()))
    }

    fn deobf_nsig(&mut self, url_params: &mut BTreeMap<String, String>) -> Result<(), DeobfError> {
        if let Some(n) = url_params.get("n") {
            let nsig = if n == &self.last_nsig {
                self.last_nsig_deobf.to_owned()
            } else {
                let nsig = self.deobf()?.deobfuscate_nsig(n)?;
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
    fn map_url(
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

        self.deobf_nsig(&mut url_params)?;
        if let Some(pot) = self.session_po_token {
            url_params.insert("pot".to_owned(), pot.to_owned());
        }

        let url = Url::parse_with_params(url_base.as_str(), url_params.iter())
            .map_err(|_| ExtractionError::InvalidData("could not combine URL".into()))?;

        Ok(UrlMapRes {
            url: url.to_string(),
            xtags: url_params.get("xtags").cloned(),
        })
    }

    fn map_video_stream(&mut self, f: player::Format) -> Result<VideoStream, ExtractionError> {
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

    fn map_audio_stream(&mut self, f: player::Format) -> Result<AudioStream, ExtractionError> {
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
                .map(|t| self.map_audio_track(t, map_res.xtags.clone())),
            drm_track_type: f.drm_track_type.map(|t| t.into()),
            drm_systems: f.drm_families.into_iter().map(|t| t.into()).collect(),
            last_modified: f.last_modified,
            // the format object carries `xtags` only on some clients; the URL
            // query parameter is the fallback rustypipe already decoded
            xtags: f.xtags.or(map_res.xtags),
        })
    }

    fn map_audio_track(&mut self, track: player::AudioTrack, xtags: Option<String>) -> AudioTrack {
        let mut lang = None;
        let mut track_type = None;

        if let Some(xtags) = xtags {
            xtags
                .split(':')
                .filter_map(|param| param.split_once('='))
                .for_each(|(k, v)| match k {
                    "lang" => {
                        lang = Some(v.to_owned());
                    }
                    "acont" => match serde_plain::from_str(v) {
                        Ok(v) => {
                            track_type = Some(v);
                        }
                        Err(_) => {
                            self.warnings
                                .push(format!("could not parse audio track type `{v}`"));
                        }
                    },
                    _ => {}
                });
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

struct UrlMapRes {
    url: String,
    xtags: Option<String>,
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

impl MapResponse<DrmLicense> for response::DrmLicense {
    fn map_response(self, _ctx: &MapRespCtx<'_>) -> Result<MapResult<DrmLicense>, ExtractionError> {
        if self.status != "LICENSE_STATUS_OK" {
            return Err(ExtractionError::InvalidData(self.status.into()));
        }

        let license = DrmLicense {
            license: data_encoding::BASE64URL
                .decode(self.license.as_str().as_bytes())
                .map_err(|_| ExtractionError::InvalidData("license: invalid b64".into()))?,
            authorized_formats: self
                .authorized_formats
                .into_iter()
                .filter_map(|f| {
                    let key: Option<[u8; 16]> = data_encoding::BASE64URL
                        .decode(f.key_id.as_bytes())
                        .ok()
                        .and_then(|k| k.try_into().ok());
                    key.map(|k| (f.track_type.into(), k))
                })
                .collect(),
        };

        Ok(MapResult {
            c: license,
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod sabr_tests {
    use super::*;
    use crate::param::Language;
    use time::UtcOffset;

    /// A trimmed, redacted anonymous `IOS` player response for
    /// `dQw4w9WgXcQ` captured on 2026-11-30. Signed stream URLs, the SABR
    /// endpoint signature, the `videoPlaybackUstreamerConfig` blob and the
    /// visitor data are replaced by fixed placeholders, so the fixture
    /// carries no usable credential; `audioTrack` and `xtags` are added
    /// because the captured video is single-audio.
    const SABR_FIXTURE: &str = include_str!("../../testfiles/player/sabr_fields_redacted.json");

    /// The video format (itag 401) and the audio format (itag 140) of
    /// [`SABR_FIXTURE`], in that order.
    const VIDEO_ITAG: u32 = 401;
    const AUDIO_ITAG: u32 = 140;

    /// Maps [`SABR_FIXTURE`] with the JSON value at `remove_path` (dotted)
    /// taken out, so the absent case can be checked too.
    fn map_sabr_fixture(remove_path: Option<&str>) -> VideoPlayer {
        let mut value: serde_json::Value =
            serde_json::from_str(SABR_FIXTURE).expect("fixture is valid JSON");
        if let Some(path) = remove_path {
            let (parent_path, key) = match path.rsplit_once('.') {
                Some((parent, key)) => (parent, key),
                None => ("", path),
            };
            let mut node = &mut value;
            for part in parent_path.split('.') {
                if part.is_empty() {
                    continue;
                }
                node = match part.parse::<usize>() {
                    Ok(index) => &mut node[index],
                    Err(_) => &mut node[part],
                };
            }
            let removed = node
                .as_object_mut()
                .expect("path points at an object")
                .remove(key);
            assert!(removed.is_some(), "{path} missing from the fixture");
        }

        let player: response::Player =
            serde_json::from_value(value).expect("fixture deserializes as a player response");
        let map_res = player
            .map_response(&MapRespCtx {
                id: "dQw4w9WgXcQ",
                lang: Language::En,
                utc_offset: UtcOffset::UTC,
                deobf: None,
                visitor_data: None,
                client_type: ClientType::Ios,
                artist: None,
                authenticated: false,
                session_po_token: None,
            })
            .expect("fixture maps");
        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        map_res.c
    }

    #[test]
    fn sabr_inputs_are_mapped() {
        let player = map_sabr_fixture(None);

        assert_eq!(
            player.server_abr_streaming_url.as_deref(),
            Some("https://sabr.example.invalid/videoplayback?sabr=REDACTED-signed-url")
        );
        assert_eq!(
            player.video_playback_ustreamer_config.as_deref(),
            Some("REDACTED-videoPlaybackUstreamerConfig")
        );

        let video = player
            .video_only_streams
            .iter()
            .find(|s| s.itag == VIDEO_ITAG)
            .expect("fixture has the itag 401 video stream");
        assert_eq!(video.last_modified.as_deref(), Some("1766961226342025"));
        assert_eq!(video.xtags, None, "the video format carries no xtags");
        assert_eq!(video.init_range, Some(0..700));
        assert_eq!(video.index_range, Some(701..1188));
        assert_eq!(video.bitrate, 17_400_774);
        assert_eq!(video.duration_ms, Some(213_040));

        let audio = player
            .audio_streams
            .iter()
            .find(|s| s.itag == AUDIO_ITAG)
            .expect("fixture has the itag 140 audio stream");
        assert_eq!(audio.last_modified.as_deref(), Some("1766955925572207"));
        assert_eq!(audio.xtags.as_deref(), Some("lang:en-0"));
        assert_eq!(audio.init_range, Some(0..722));
        assert_eq!(audio.index_range, Some(723..1018));
        assert_eq!(
            audio.track.as_ref().map(|t| t.id.as_str()),
            Some("en-0"),
            "the audio track id comes from audioTrack.id"
        );
        assert_eq!(
            audio.track.as_ref().map(|t| t.is_default),
            Some(true),
            "the default flag comes from audioTrack.audioIsDefault"
        );
    }

    #[test]
    fn signed_values_are_not_in_debug_output() {
        let player: response::Player =
            serde_json::from_str(SABR_FIXTURE).expect("fixture deserializes as a player response");
        let shown = format!("{player:?}");
        for secret in [
            "REDACTED-signed-url",
            "REDACTED-videoPlaybackUstreamerConfig",
        ] {
            assert!(SABR_FIXTURE.contains(secret), "{secret} is in the fixture");
            assert!(!shown.contains(secret), "{secret} is shown");
        }
    }

    #[test]
    fn sabr_inputs_absent_still_parse() {
        for path in [
            "streamingData.serverAbrStreamingUrl",
            "playerConfig.mediaCommonConfig.mediaUstreamerRequestConfig.videoPlaybackUstreamerConfig",
            "playerConfig.mediaCommonConfig",
            "playerConfig",
            "streamingData.adaptiveFormats.0.lastModified",
            "streamingData.adaptiveFormats.1.xtags",
        ] {
            let player = map_sabr_fixture(Some(path));

            // Plain playback keeps working without the SABR inputs.
            assert_eq!(player.client_type, ClientType::Ios);
            assert!(player.details.duration > 0, "duration is mapped");
            assert!(!player.video_only_streams.is_empty());
            assert!(!player.audio_streams.is_empty());

            match path {
                "streamingData.serverAbrStreamingUrl" => {
                    assert_eq!(player.server_abr_streaming_url, None);
                    assert!(
                        player.video_playback_ustreamer_config.is_some(),
                        "dropping the SABR URL must not drop the ustreamer config"
                    );
                }
                "playerConfig.mediaCommonConfig.mediaUstreamerRequestConfig.videoPlaybackUstreamerConfig"
                | "playerConfig.mediaCommonConfig"
                | "playerConfig" => {
                    assert_eq!(
                        player.video_playback_ustreamer_config, None,
                        "no ustreamer config at {path}"
                    );
                }
                "streamingData.adaptiveFormats.0.lastModified" => {
                    assert_eq!(player.video_only_streams[0].last_modified, None);
                }
                _ => {
                    let audio = &player.audio_streams[0];
                    assert_eq!(audio.xtags, None);
                    assert_eq!(
                        audio.track.as_ref().and_then(|t| t.lang.as_deref()),
                        None,
                        "without xtags there is no language to read"
                    );
                    assert_eq!(
                        audio.track.as_ref().map(|t| t.id.as_str()),
                        Some("en-0"),
                        "the track id is read from audioTrack, not from xtags"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs::File;
    use std::io::BufReader;

    use path_macro::path;
    use rstest::rstest;
    use time::UtcOffset;

    use super::*;
    use crate::deobfuscate::DeobfData;
    use crate::param::Language;
    use crate::util::tests::TESTFILES;

    /// The requests `first_player` makes for clients that answer with `answer`
    fn asked_clients(
        auth: Option<bool>,
        logins: &[ClientType],
        answer: impl Fn(ClientType, bool) -> Option<UnavailabilityReason>,
    ) -> (Vec<(ClientType, bool)>, bool) {
        let asked = RefCell::new(Vec::new());
        let res = tokio_test::block_on(first_player(
            &[ClientType::Desktop, ClientType::Tv, ClientType::Ios],
            auth,
            |client| logins.contains(&client),
            |client, signed_in| {
                asked.borrow_mut().push((client, signed_in));
                let res = match answer(client, signed_in) {
                    None => Ok(()),
                    Some(reason) => Err(Error::Extraction(ExtractionError::Unavailable {
                        reason,
                        msg: String::new(),
                    })),
                };
                async move { res }
            },
        ));
        (asked.into_inner(), res.is_ok())
    }

    #[test]
    fn the_client_that_asked_for_a_login_is_asked_again_with_it() {
        let age_restricted =
            |_, signed_in: bool| (!signed_in).then_some(UnavailabilityReason::AgeRestricted);
        assert_eq!(
            asked_clients(None, &[ClientType::Desktop], age_restricted),
            (
                vec![(ClientType::Desktop, false), (ClientType::Desktop, true)],
                true
            )
        );
        // Without a login, or without permission to use it, that is the answer
        for (auth, logins) in [(None, &[][..]), (Some(false), &[ClientType::Desktop][..])] {
            assert_eq!(
                asked_clients(auth, logins, age_restricted),
                (vec![(ClientType::Desktop, false)], false)
            );
        }
    }

    /// Another client can have the video, so the next one has to be asked
    #[test]
    fn a_refused_tv_client_is_not_an_unplayable_video() {
        let status = serde_json::from_str::<PlayabilityStatus>(
            r#"{"status": "UNPLAYABLE", "reason": "The page needs to be reloaded."}"#,
        )
        .unwrap();
        let err = check_playability(status).unwrap_err();
        assert!(err.switch_client(), "{err:?}");
        assert!(!Error::from(err).should_retry());
    }

    #[test]
    fn clients_are_asked_once_in_their_order() {
        let unsupported = |_, _| Some(UnavailabilityReason::UnsupportedClient);
        let all = [ClientType::Desktop, ClientType::Tv, ClientType::Ios];
        assert_eq!(
            asked_clients(None, &[], unsupported),
            (all.map(|client| (client, false)).to_vec(), false)
        );
        assert_eq!(
            asked_clients(Some(true), &[ClientType::Tv], unsupported),
            (vec![(ClientType::Tv, true)], false)
        );
    }

    static DEOBF_DATA: Lazy<DeobfData> = Lazy::new(|| {
        DeobfData {
        js_url: "https://www.youtube.com/s/player/c8b8a173/player_ias.vflset/en_US/base.js".to_owned(),
        sig_fn: "var oB={B4:function(a){a.reverse()},xm:function(a,b){a.splice(0,b)},dC:function(a,b){var c=a[0];a[0]=a[b%a.length];a[b%a.length]=c}};var Vva=function(a){a=a.split(\"\");oB.dC(a,42);oB.xm(a,3);oB.dC(a,48);oB.B4(a,68);return a.join(\"\")};var deobf_sig=Vva;".to_owned(),
        nsig_fn: "Ska=function(a){var b=a.split(\"\"),c=[-1505243983,function(d,e){e=(e%d.length+d.length)%d.length;d.splice(-e).reverse().forEach(function(f){d.unshift(f)})},\n-1692381986,function(d,e){e=(e%d.length+d.length)%d.length;var f=d[0];d[0]=d[e];d[e]=f},\n-262444939,\"unshift\",function(d){for(var e=d.length;e;)d.push(d.splice(--e,1)[0])},\n1201502951,-546377604,-504264123,-1978377336,1042456724,function(d,e){for(e=(e%d.length+d.length)%d.length;e--;)d.unshift(d.pop())},\n711986897,406699922,-1842537993,-1678108293,1803491779,1671716087,12778705,-718839990,null,null,-1617525823,342523552,-1338406651,-399705108,-696713950,b,function(d,e){e=(e%d.length+d.length)%d.length;d.splice(0,1,d.splice(e,1,d[0])[0])},\nfunction(d,e){e=(e%d.length+d.length)%d.length;d.splice(e,1)},\n-980602034,356396192,null,-1617525823,function(d,e,f){var h=f.length;d.forEach(function(l,m,n){this.push(n[m]=f[(f.indexOf(l)-f.indexOf(this[m])+m+h--)%f.length])},e.split(\"\"))},\n-1029864222,-641353250,-1681901809,-1391247867,1707415199,-1957855835,b,function(){for(var d=64,e=[];++d-e.length-32;)switch(d){case 58:d=96;continue;case 91:d=44;break;case 65:d=47;continue;case 46:d=153;case 123:d-=58;default:e.push(String.fromCharCode(d))}return e},\n-1936558978,-1505243983,function(d){d.reverse()},\n1296889058,-1813915420,-943019300,function(d,e,f){var h=f.length;d.forEach(function(l,m,n){this.push(n[m]=f[(f.indexOf(l)-f.indexOf(this[m])+m+h--)%f.length])},e.split(\"\"))},\n\"join\",b,-2061642263];c[21]=c;c[22]=c;c[33]=c;try{c[3](c[33],c[9]),c[29](c[22],c[25]),c[29](c[22],c[19]),c[29](c[33],c[17]),c[29](c[21],c[2]),c[29](c[42],c[10]),c[1](c[52],c[40]),c[12](c[28],c[8]),c[29](c[21],c[45]),c[1](c[21],c[48]),c[44](c[26]),c[39](c[5],c[2]),c[31](c[53],c[16]),c[30](c[29],c[8]),c[51](c[29],c[6],c[44]()),c[4](c[43],c[1]),c[2](c[23],c[42]),c[2](c[0],c[46]),c[38](c[14],c[52]),c[32](c[5]),c[26](c[29],c[46]),c[26](c[5],c[13]),c[28](c[1],c[37]),c[26](c[31],c[13]),c[26](c[1],c[34]),\nc[46](c[1],c[32],c[40]()),c[26](c[50],c[44]),c[17](c[50],c[51]),c[0](c[3],c[24]),c[32](c[13]),c[43](c[3],c[51]),c[0](c[34],c[17]),c[16](c[45],c[53]),c[29](c[44],c[13]),c[42](c[1],c[50]),c[47](c[22],c[53]),c[37](c[22]),c[13](c[52],c[21]),c[6](c[43],c[34]),c[6](c[31],c[46])}catch(d){return\"enhanced_except_gZYB_un-_w8_\"+a}return b.join(\"\")};var deobf_nsig=Ska;".to_owned(),
        sts: "19201".to_owned(),
    }
    });

    /// The browser's fields in the browser's order (capture 2026-12-27)
    #[rstest]
    #[case::typed_url(None, "")]
    #[case::clicked_link(Some("linkparams"), r#""params":"linkparams","#)]
    fn get_watch_body_is_laid_out_like_the_browsers(
        #[case] params: Option<&str>,
        #[case] expected_params: &str,
    ) {
        let body = get_watch_body("dQw4w9WgXcQ", "/watch?v=dQw4w9WgXcQ", "20802", params, None);
        let expected = [
            r#"{"playerRequest":{"videoId":"dQw4w9WgXcQ","#,
            expected_params,
            r#""playbackContext":{"contentPlaybackContext":{"#,
            r#""currentUrl":"/watch?v=dQw4w9WgXcQ","vis":0,"splay":false,"#,
            r#""autoCaptionsDefaultOn":false,"autonavState":"STATE_NONE","#,
            r#""html5Preference":"HTML5_PREF_WANTS","signatureTimestamp":20802,"#,
            r#""referer":"https://www.youtube.com/","lactMilliseconds":"-1","#,
            r#""watchAmbientModeContext":{"hasShownAmbientMode":true,"#,
            r#""watchAmbientModeEnabled":true}},"#,
            r#""devicePlaybackCapabilities":{"supportsVp9Encoding":true,"supportXhr":true}},"#,
            r#""racyCheckOk":true,"contentCheckOk":true},"#,
            r#""watchNextRequest":{"videoId":"dQw4w9WgXcQ","racyCheckOk":true,"#,
            r#""contentCheckOk":true,"autonavState":"STATE_NONE","#,
            r#""playbackContext":{"vis":0,"lactMilliseconds":"-1"},"captionsRequested":false}}"#,
        ]
        .concat();
        assert_eq!(serde_json::to_string(&body).unwrap(), expected);
    }

    #[rstest]
    #[case::desktop(ClientType::Desktop)]
    #[case::desktop_music(ClientType::DesktopMusic)]
    #[case::tv(ClientType::Tv)]
    #[case::android(ClientType::Android)]
    #[case::ios(ClientType::Ios)]
    fn map_player_data(#[case] client_type: ClientType) {
        let name = serde_plain::to_string(&client_type)
            .unwrap()
            .replace('_', "");
        let json_path = path!(*TESTFILES / "player" / format!("{name}_video.json"));
        let json_file = File::open(json_path).unwrap();

        let resp: response::Player = serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res = resp
            .map_response(&MapRespCtx {
                id: "pPvd8UxmSbQ",
                lang: Language::En,
                utc_offset: UtcOffset::UTC,
                deobf: Some(&DEOBF_DATA),
                visitor_data: None,
                client_type,
                artist: None,
                authenticated: false,
                session_po_token: None,
            })
            .unwrap();

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_player_data_{name}"), map_res.c, {
            ".valid_until" => "[date]",
            ".playback_tracking.cpn" => "[random]",
        });
    }

    /// A faulty frameset is left out instead of dividing by zero or overflowing
    #[test]
    fn storyboards_without_a_page_size_are_skipped() {
        let framesets = map_storyboards(
            "https://i.ytimg.com/sb/a/storyboard3_L$L/$N.jpg?sqp=b\
             |48#27#100#0#10#0#default#rs$c\
             |48#27#100#65536#65536#0#default#rs$c\
             |160#90#131#5#5#2000#M$M#rs$d",
        )
        .unwrap();
        assert_eq!(framesets.len(), 1, "only the last frameset is valid");
        assert_eq!(framesets[0].page_count, 6);
        assert_eq!(
            framesets[0].url_template,
            "https://i.ytimg.com/sb/a/storyboard3_L2/M$M.jpg?sqp=b&sigh=rs$d"
        );
    }

    #[rstest]
    #[case::url(Some("signed.example/videoplayback?sig=SECRET"), None)]
    #[case::cipher(None, Some("s=SECRET&sp=sig&url=https://signed.example/?ei=SECRET"))]
    fn url_errors_do_not_name_the_signed_url(
        #[case] url: Option<&str>,
        #[case] signature_cipher: Option<&str>,
    ) {
        let mut mapper = StreamsMapper::new(None, None).unwrap();
        let error = mapper
            .map_url(url, signature_cipher)
            .err()
            .expect("neither can be mapped without a deobfuscator");
        assert!(
            !error.to_string().contains("SECRET"),
            "signed values in `{error}`"
        );
    }

    #[test]
    fn cipher_to_url() {
        let signature_cipher = "s=w%3DAe%3DA6aDNQLkViKS7LOm9QtxZJHKwb53riq9qEFw-ecBWJCAiA%3DcEg0tn3dty9jEHszfzh4Ud__bg9CEHVx4ix-7dKsIPAhIQRw8JQ0qOA&sp=sig&url=https://rr5---sn-h0jelnez.googlevideo.com/videoplayback%3Fexpire%3D1659376413%26ei%3Dvb7nYvH5BMK8gAfBj7ToBQ%26ip%3D2003%253Ade%253Aaf06%253A6300%253Ac750%253A1b77%253Ac74a%253A80e3%26id%3Do-AB_BABwrXZJN428ZwDxq5ScPn2AbcGODnRlTVhCQ3mj2%26itag%3D251%26source%3Dyoutube%26requiressl%3Dyes%26mh%3DhH%26mm%3D31%252C26%26mn%3Dsn-h0jelnez%252Csn-4g5ednsl%26ms%3Dau%252Conr%26mv%3Dm%26mvi%3D5%26pl%3D37%26initcwndbps%3D1588750%26spc%3DlT-Khi831z8dTejFIRCvCEwx_6romtM%26vprv%3D1%26mime%3Daudio%252Fwebm%26ns%3Db_Mq_qlTFcSGlG9RpwpM9xQH%26gir%3Dyes%26clen%3D3781277%26dur%3D229.301%26lmt%3D1655510291473933%26mt%3D1659354538%26fvip%3D5%26keepalive%3Dyes%26fexp%3D24001373%252C24007246%26c%3DWEB%26rbqsm%3Dfr%26txp%3D4532434%26n%3Dd2g6G2hVqWIXxedQ%26sparams%3Dexpire%252Cei%252Cip%252Cid%252Citag%252Csource%252Crequiressl%252Cspc%252Cvprv%252Cmime%252Cns%252Cgir%252Cclen%252Cdur%252Clmt%26lsparams%3Dmh%252Cmm%252Cmn%252Cms%252Cmv%252Cmvi%252Cpl%252Cinitcwndbps%26lsig%3DAG3C_xAwRQIgCKCGJ1iu4wlaGXy3jcJyU3inh9dr1FIfqYOZEG_MdmACIQCbungkQYFk7EhD6K2YvLaHFMjKOFWjw001_tLb0lPDtg%253D%253D";
        let mut mapper = StreamsMapper::new(Some(&DEOBF_DATA), None).unwrap();
        let url = mapper.map_url(None, Some(signature_cipher)).unwrap().url;

        assert_eq!(url, "https://rr5---sn-h0jelnez.googlevideo.com/videoplayback?c=WEB&clen=3781277&dur=229.301&ei=vb7nYvH5BMK8gAfBj7ToBQ&expire=1659376413&fexp=24001373%2C24007246&fvip=5&gir=yes&id=o-AB_BABwrXZJN428ZwDxq5ScPn2AbcGODnRlTVhCQ3mj2&initcwndbps=1588750&ip=2003%3Ade%3Aaf06%3A6300%3Ac750%3A1b77%3Ac74a%3A80e3&itag=251&keepalive=yes&lmt=1655510291473933&lsig=AG3C_xAwRQIgCKCGJ1iu4wlaGXy3jcJyU3inh9dr1FIfqYOZEG_MdmACIQCbungkQYFk7EhD6K2YvLaHFMjKOFWjw001_tLb0lPDtg%3D%3D&lsparams=mh%2Cmm%2Cmn%2Cms%2Cmv%2Cmvi%2Cpl%2Cinitcwndbps&mh=hH&mime=audio%2Fwebm&mm=31%2C26&mn=sn-h0jelnez%2Csn-4g5ednsl&ms=au%2Conr&mt=1659354538&mv=m&mvi=5&n=XzXGSfGusw6OCQ&ns=b_Mq_qlTFcSGlG9RpwpM9xQH&pl=37&rbqsm=fr&requiressl=yes&sig=AOq0QJ8wRQIhAPIsKd7-xi4xVHEC9gb__dU4hzfzsHEj9ytd3nt0gEceAiACJWBcw-wFEq9qir35bwKHJZxtQ9mOL7SKiVkLQNDa6A%3D%3D&source=youtube&sparams=expire%2Cei%2Cip%2Cid%2Citag%2Csource%2Crequiressl%2Cspc%2Cvprv%2Cmime%2Cns%2Cgir%2Cclen%2Cdur%2Clmt&spc=lT-Khi831z8dTejFIRCvCEwx_6romtM&txp=4532434&vprv=1");
    }
}
