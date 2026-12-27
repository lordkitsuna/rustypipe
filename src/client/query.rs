//! A [`RustyPipeQuery`] and the options it runs with

use std::borrow::Cow;
use std::sync::Arc;

use time::UtcOffset;

use crate::error::{AuthError, Error};
use crate::param::{Country, Language};
use crate::report::RustyPipeInfo;

use super::login_cookie::AuthCookie;
use super::{browser_profile, innertube_client_identity, ClientType, RustyPipe, UserAuthCookie};

#[derive(Clone)]
pub(super) struct RustyPipeOpts {
    pub(super) lang: Language,
    pub(super) country: Country,
    pub(super) timezone: Option<String>,
    pub(super) utc_offset_minutes: i16,
    pub(super) report: bool,
    pub(super) strict: bool,
    pub(super) auth: Option<bool>,
    pub(super) visitor_data: Option<String>,
    /// Per-query login cookie; replaces every client-wide credential
    /// while set.
    pub(super) auth_cookie_override: Option<Arc<AuthCookie>>,
}

impl Default for RustyPipeOpts {
    fn default() -> Self {
        Self {
            lang: Language::En,
            country: Country::Us,
            timezone: None,
            utc_offset_minutes: 0,
            report: false,
            strict: false,
            auth: None,
            visitor_data: None,
            auth_cookie_override: None,
        }
    }
}

/// # RustyPipe query
///
/// ## Queries
///
/// ### YouTube
///
/// - **Video**
///   - [`player`](RustyPipeQuery::player)
///   - [`video_details`](RustyPipeQuery::video_details)
///   - [`video_comments`](RustyPipeQuery::video_comments)
/// - **Channel**
///   - [`channel_videos`](RustyPipeQuery::channel_videos)
///   - [`channel_videos_order`](RustyPipeQuery::channel_videos_order)
///   - [`channel_videos_tab`](RustyPipeQuery::channel_videos_tab)
///   - [`channel_videos_tab_order`](RustyPipeQuery::channel_videos_tab_order)
///   - [`channel_playlists`](RustyPipeQuery::channel_playlists)
///   - [`channel_search`](RustyPipeQuery::channel_search)
///   - [`channel_info`](RustyPipeQuery::channel_info)
///   - [`channel_rss`](RustyPipeQuery::channel_rss) (🔒 Feature `rss`)
/// - **Playlist** [`playlist`](RustyPipeQuery::playlist)
/// - **Search**
///   - [`search`](RustyPipeQuery::search)
///   - [`search_filter`](RustyPipeQuery::search_filter)
///   - [`search_suggestion`](RustyPipeQuery::search_suggestion)
/// - **Trending** [`trending`](RustyPipeQuery::trending)
/// - **Resolver** (convert URLs and strings to YouTube IDs)
///   - [`resolve_url`](RustyPipeQuery::resolve_url)
///   - [`resolve_string`](RustyPipeQuery::resolve_string)
///
/// ### YouTube Music
///
/// - **Playlist** [`music_playlist`](RustyPipeQuery::music_playlist)
/// - **Album** [`music_album`](RustyPipeQuery::music_album)
/// - **Artist** [`music_artist`](RustyPipeQuery::music_artist)
/// - **Search**
///   - [`music_search`](RustyPipeQuery::music_search)
///   - [`music_search_tracks`](RustyPipeQuery::music_search_tracks)
///   - [`music_search_videos`](RustyPipeQuery::music_search_videos)
///   - [`music_search_albums`](RustyPipeQuery::music_search_albums)
///   - [`music_search_artists`](RustyPipeQuery::music_search_artists)
///   - [`music_search_playlists`](RustyPipeQuery::music_search_playlists)
///   - [`music_search_suggestion`](RustyPipeQuery::music_search_suggestion)
/// - **Radio**
///   - [`music_radio`](RustyPipeQuery::music_radio)
///   - [`music_radio_playlist`](RustyPipeQuery::music_radio_playlist)
///   - [`music_radio_track`](RustyPipeQuery::music_radio_track)
/// - **Track details**
///   - [`music_details`](RustyPipeQuery::music_details)
///   - [`music_lyrics`](RustyPipeQuery::music_lyrics)
///   - [`music_related`](RustyPipeQuery::music_related)
/// - **Moods/Genres**
///   - [`music_genres`](RustyPipeQuery::music_genres)
///   - [`music_genre`](RustyPipeQuery::music_genre)
/// - **Charts** [`music_charts`](RustyPipeQuery::music_charts)
/// - **New**
///   - [`music_new_albums`](RustyPipeQuery::music_new_albums)
///   - [`music_new_videos`](RustyPipeQuery::music_new_videos)
///
/// ### User data (🔒 Feature `userdata`)
///
/// - **Playback history**
///   - [`history`](RustyPipeQuery::history)
///   - [`history_search`](RustyPipeQuery::history_search)
///   - [`music_history`](RustyPipeQuery::music_history)
/// - **YouTube library**
///   - [`liked_videos`](RustyPipeQuery::liked_videos)
///   - [`watch_later`](RustyPipeQuery::watch_later)
///   - [`saved_playlists`](RustyPipeQuery::saved_playlists)
/// - **Music library**
///   - [`music_saved_artists`](RustyPipeQuery::music_saved_artists)
///   - [`music_saved_albums`](RustyPipeQuery::music_saved_albums)
///   - [`music_saved_tracks`](RustyPipeQuery::music_saved_tracks)
///   - [`music_saved_playlists`](RustyPipeQuery::music_saved_playlists)
///   - [`music_liked_tracks`](RustyPipeQuery::music_liked_tracks)
/// - **Subscriptions**
///   - [`subscriptions`](RustyPipeQuery::subscriptions)
///   - [`subscription_feed`](RustyPipeQuery::subscription_feed)
///
/// ## Options
///
/// You can set the language, country and visitor data ID for individual requests.
///
/// ```
/// # use rustypipe::client::RustyPipe;
/// let rp = RustyPipe::new();
/// rp.query()
///     .country(rustypipe::param::Country::De)
///     .lang(rustypipe::param::Language::De)
///     .visitor_data("CgthZVRCd1dkbTlRWSj3v_miBg%3D%3D")
///     .player("ZeerrnuLi5E");
/// ```
#[derive(Clone)]
pub struct RustyPipeQuery {
    pub(super) client: RustyPipe,
    pub(super) opts: RustyPipeOpts,
}

impl RustyPipeQuery {
    /// Set the language parameter used when accessing the YouTube API
    ///
    /// This will change multilanguage video titles, descriptions and textual dates
    #[must_use]
    pub fn lang(mut self, lang: Language) -> Self {
        self.opts.lang = lang;
        self
    }

    /// Set the country parameter used when accessing the YouTube API.
    ///
    /// This will change trends and recommended content.
    #[must_use]
    pub fn country(mut self, country: Country) -> Self {
        self.opts.country = validate_country(country);
        self
    }

    /// Set the timezone and its associated UTC offset in minutes used
    /// when accessing the YouTube API.
    ///
    /// The Desktop client does not use it: it states the timezone of its
    /// [`BrowserProfile`](crate::client::BrowserProfile).
    #[must_use]
    pub fn timezone<S: Into<String>>(mut self, timezone: S, utc_offset_minutes: i16) -> Self {
        self.opts.timezone = Some(timezone.into());
        self.opts.utc_offset_minutes = utc_offset_minutes;
        self
    }

    /// Access the YouTube API using the local system timezone
    ///
    /// Not used by the Desktop client, see [`RustyPipeQuery::timezone`].
    #[must_use]
    pub fn timezone_local(self) -> Self {
        let (timezone, utc_offset_minutes) = local_tz_offset();
        self.timezone(timezone, utc_offset_minutes)
    }

    /// Generate a report on every operation.
    ///
    /// This should only be used for debugging.
    #[must_use]
    pub fn report(mut self) -> Self {
        self.opts.report = true;
        self
    }

    /// Enable strict mode, causing operations to fail if there
    /// are warnings during deserialization (e.g. invalid items).
    ///
    /// This should only be used for testing.
    #[must_use]
    pub fn strict(mut self) -> Self {
        self.opts.strict = true;
        self
    }

    /// Enable authentication for this request
    ///
    /// Depending on the client type RustyPipe uses either the authentication cookie or the
    /// OAuth token to authenticate requests.
    #[must_use]
    pub fn authenticated(mut self) -> Self {
        self.opts.auth = Some(true);
        self
    }

    /// Disable authentication for this request
    #[must_use]
    pub fn unauthenticated(mut self) -> Self {
        self.opts.auth = Some(false);
        self
    }

    /// Use a caller-owned login cookie for this query instead of the
    /// client-wide credentials.
    ///
    /// The cookie authenticates browser-based clients (Desktop,
    /// DesktopMusic, Mobile) whenever authentication is on for the query
    /// ([`RustyPipeQuery::authenticated`], or the automatic login retry of
    /// [`RustyPipeQuery::player_from_clients`]). While it is set, the
    /// client-wide cookie and OAuth token are never used: the TV client
    /// counts as having no login.
    #[must_use]
    pub fn user_auth_cookie(mut self, cookie: &UserAuthCookie) -> Self {
        self.opts.auth_cookie_override = Some(Arc::new(cookie.0.clone()));
        self
    }

    /// The login cookie for web clients: the per-query cookie if set, else
    /// the client-wide one.
    pub(super) fn web_auth_cookie(&self) -> Result<AuthCookie, Error> {
        match &self.opts.auth_cookie_override {
            Some(cookie) => Ok(cookie.as_ref().clone()),
            None => self.client.user_auth_cookie(),
        }
    }

    /// This query with the login cookie of this moment, for one request.
    ///
    /// A request reads the cookie several times. If the client-wide one is replaced
    /// meanwhile, the visitor data or consistency token of one login must not be
    /// sent with the other.
    pub(super) fn with_fixed_login(&self, ctype: ClientType) -> Cow<'_, Self> {
        if self.opts.auth != Some(true)
            || !ctype.is_web()
            || self.opts.auth_cookie_override.is_some()
        {
            return Cow::Borrowed(self);
        }
        // Without a login the request itself returns the error
        let Ok(cookie) = self.client.user_auth_cookie() else {
            return Cow::Borrowed(self);
        };
        let mut query = self.clone();
        query.opts.auth_cookie_override = Some(Arc::new(cookie));
        Cow::Owned(query)
    }

    /// The datasync ID of the login used by this query (PO token identity).
    pub(crate) fn auth_datasync_id(&self) -> Result<String, Error> {
        match &self.opts.auth_cookie_override {
            Some(cookie) => cookie
                .user_syncid
                .clone()
                .ok_or(Error::Auth(AuthError::NoLogin)),
            None => self.client.user_auth_datasync_id(),
        }
    }

    /// Set the YouTube visitor data ID
    ///
    /// YouTube gives each visitor an ID, which is used for personalized recommendations.
    /// Every request names one. By default, anonymous requests pick a random ID from up to
    /// 20 that RustyPipe requested itself, and each login has an ID of its own. They are
    /// replaced over time and not stored.
    ///
    /// This option allows you to manually set the visitor data ID of your query,
    /// allowing you to get personalized recommendations or reproduce A/B tests.
    ///
    /// Note that YouTube has a rate limit on the number of requests from a single
    /// visitor, so you should not use the same vistor data cookie for batch operations.
    #[must_use]
    pub fn visitor_data<S: Into<String>>(mut self, visitor_data: S) -> Self {
        self.opts.visitor_data = Some(visitor_data.into());
        self
    }

    /// Set the YouTube visitor data ID to an optional value
    ///
    /// see also [`RustyPipeQuery::visitor_data`]
    #[must_use]
    pub fn visitor_data_opt<S: Into<String>>(mut self, visitor_data: Option<S>) -> Self {
        self.opts.visitor_data = visitor_data.map(S::into);
        self
    }

    /// The UTC offset that a request with the given client states
    pub(super) fn utc_offset_minutes(&self, ctype: ClientType) -> i16 {
        if ctype == ClientType::Desktop {
            browser_profile().utc_offset_minutes
        } else {
            self.opts.utc_offset_minutes
        }
    }

    /// Get the user agent for the given client type
    ///
    /// This can be used for additional HTTP requests (e.g. downloading/streaming)
    pub fn user_agent(&self, ctype: ClientType) -> Cow<'_, str> {
        match ctype {
            ClientType::Desktop => Cow::Owned(browser_profile().user_agent.clone()),
            ClientType::DesktopMusic => Cow::Borrowed(&self.client.inner.user_agent),
            // Constant-derived user agents live in one place.
            other => innertube_client_identity(other).user_agent,
        }
    }

    /// Return `true` if the client has stored login credentials for the given client type
    /// and authentication has not been disabled
    pub fn auth_enabled(&self, ctype: ClientType) -> bool {
        if self.opts.auth == Some(false) {
            return false;
        }
        if self.opts.auth_cookie_override.is_some() {
            return ctype.is_web();
        }
        if ctype.is_web() {
            self.client.inner.cache.has_auth_cookie()
        } else if ctype == ClientType::Tv {
            self.client.inner.cache.has_oauth_token()
        } else {
            false
        }
    }

    /// Filter the given list of client types and iterate over those which have login credentials available.
    pub fn auth_enabled_clients<'a>(
        &self,
        clients: &'a [ClientType],
    ) -> impl Iterator<Item = ClientType> + 'a {
        let (has_cookie, has_token) = if self.opts.auth == Some(false) {
            (false, false)
        } else if self.opts.auth_cookie_override.is_some() {
            (true, false)
        } else {
            let cache = &self.client.inner.cache;
            (cache.has_auth_cookie(), cache.has_oauth_token())
        };

        clients
            .iter()
            .filter(move |c| {
                if c.is_web() {
                    has_cookie
                } else if **c == ClientType::Tv {
                    has_token
                } else {
                    false
                }
            })
            .copied()
    }

    /// Return the first client type from the given list which has login credentials available.
    ///
    /// Returns [`None`] if authentication has been disabled or there are no available client types.
    pub fn auth_enabled_client(&self, clients: &[ClientType]) -> Option<ClientType> {
        self.auth_enabled_clients(clients).next()
    }

    /// Get a YouTube visitor data ID, which is necessary for certain requests
    ///
    /// An authenticated query gets the ID of its login.
    pub async fn get_visitor_data(&self, force_new: bool) -> Result<String, Error> {
        if force_new {
            let cache = &self.client.inner.visitor_data_cache;
            return match self.login_key(ClientType::Desktop) {
                Some(login) => cache.new_for_login(&login).await,
                None => cache.new_visitor_data().await,
            };
        }
        self.visitor_data_for(ClientType::Desktop).await
    }

    /// The visitor data ID for a request with the given client: the one set for
    /// this query, else that of the login the request carries, else an anonymous one
    pub(super) async fn visitor_data_for(&self, ctype: ClientType) -> Result<String, Error> {
        if let Some(vd) = &self.opts.visitor_data {
            return Ok(vd.clone());
        }
        let cache = &self.client.inner.visitor_data_cache;
        match self.login_key(ctype) {
            Some(login) => cache.get_for_login(&login).await,
            None => cache.get().await,
        }
    }

    /// What tells the login of a request with the given client from others,
    /// or [`None`] if it carries none. Secret: only for use as a key in memory.
    pub(super) fn login_key(&self, ctype: ClientType) -> Option<String> {
        if self.opts.auth != Some(true) || !self.auth_enabled(ctype) {
            return None;
        }
        if ctype == ClientType::Tv {
            let token = self.client.inner.cache.oauth_token()?;
            return Some(token.refresh_token);
        }
        let cookie = self.web_auth_cookie().ok()?;
        Some(cookie.datasync_id().unwrap_or(cookie.cookie))
    }

    /// Remove a YouTube visitor data ID from the cache so it is not used again
    pub fn remove_visitor_data(&self, visitor_data: &str) {
        self.client.inner.visitor_data_cache.remove(visitor_data);
    }

    /// Get a new RustyPipeInfo object for reports
    pub(super) fn rp_info(&self) -> RustyPipeInfo<'_> {
        RustyPipeInfo::new(
            Some(self.opts.lang),
            self.client
                .inner
                .botguard
                .as_ref()
                .map(|bg| bg.version.as_str()),
        )
    }
}

impl AsRef<RustyPipeQuery> for RustyPipeQuery {
    fn as_ref(&self) -> &RustyPipeQuery {
        self
    }
}

pub(super) fn validate_country(country: Country) -> Country {
    if country == Country::Zz {
        tracing::warn!("Country:Zz (Global) can only be used for fetching music charts, falling back to Country:Us");
        Country::Us
    } else {
        country
    }
}

pub(super) fn local_tz_offset() -> (String, i16) {
    match (
        localzone::get_local_zone().ok_or(Error::Other("could not get local timezone".into())),
        UtcOffset::current_local_offset().map_err(|_| Error::Other("indeterminate offset".into())),
    ) {
        (Ok(timezone), Ok(offset)) => (timezone, offset.whole_minutes()),
        (Err(e), _) | (_, Err(e)) => {
            tracing::error!("{e}");
            ("UTC".to_owned(), 0)
        }
    }
}
