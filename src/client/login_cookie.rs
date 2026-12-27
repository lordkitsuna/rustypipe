//! Login cookies of the web clients: client-wide, or owned by the caller

use regex::Regex;
use reqwest::header;
use serde::{Deserialize, Serialize};

use crate::error::{AuthError, Error, ExtractionError};
use crate::util;

use super::RustyPipe;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct AuthCookie {
    pub(super) cookie: String,
    #[serde(alias = "account_syncid", skip_serializing_if = "Option::is_none")]
    pub(super) channel_syncid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) user_syncid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) session_index: Option<String>,
}

impl AuthCookie {
    pub(super) fn new(cookie: String) -> Self {
        Self {
            cookie,
            channel_syncid: None,
            session_index: None,
            user_syncid: None,
        }
    }

    /// See [`UserAuthCookie::datasync_id`]
    pub(super) fn datasync_id(&self) -> Option<String> {
        let user = self.user_syncid.as_deref()?;
        Some(match self.channel_syncid.as_deref() {
            Some(channel) => format!("{channel}||{user}"),
            None => format!("{user}||"),
        })
    }
}

/// A YouTube login cookie owned by the caller and attached to individual
/// queries with
/// [`RustyPipeQuery::user_auth_cookie`](super::RustyPipeQuery::user_auth_cookie) (rustpiped patch 11:
/// per-call credentials).
///
/// Unlike [`RustyPipe::user_auth_set_cookie`], it is never stored in the
/// client cache or written to the storage directory, and a query carrying
/// one never falls back to the client-wide cookie or OAuth token. Its
/// `Debug` output never shows the cookie.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserAuthCookie(pub(super) AuthCookie);

impl UserAuthCookie {
    /// Wrap a raw `Cookie` header value (`NAME=value; NAME2=value2`).
    ///
    /// Without [`RustyPipe::user_auth_resolve_cookie`] the session headers
    /// (`X-Goog-AuthUser`, `X-Goog-PageId`, the datasync ID needed for PO
    /// tokens) are unknown; YouTube then uses the account's default
    /// profile.
    pub fn new<S: Into<String>>(cookie: S) -> Result<Self, Error> {
        let cookie = cookie.into();
        if cookie.trim().is_empty() {
            return Err(Error::Auth(AuthError::NoLogin));
        }
        Ok(Self(AuthCookie::new(cookie)))
    }

    /// Parse the `.youtube.com` cookies of a Netscape HTTP Cookie File.
    pub fn from_cookie_txt(cookies: &str) -> Result<Self, Error> {
        Self::new(util::parse_netscape_cookies(cookies, ".youtube.com")?)
    }

    /// `true` once the session headers were resolved.
    pub fn has_session_headers(&self) -> bool {
        self.0.session_index.is_some()
    }

    /// The login's full datasync ID as YouTube's page states it
    /// (`user_syncid||` for a primary channel, `channel_syncid||user_syncid`
    /// otherwise), known once [`RustyPipe::user_auth_resolve_cookie`] ran.
    pub fn datasync_id(&self) -> Option<String> {
        self.0.datasync_id()
    }
}

impl std::fmt::Debug for UserAuthCookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserAuthCookie")
            .field("cookie_len", &self.0.cookie.len())
            .field("has_session_headers", &self.has_session_headers())
            .finish()
    }
}

impl RustyPipe {
    /// Get a copy of the authentication cookie from the cache
    pub(super) fn user_auth_cookie(&self) -> Result<AuthCookie, Error> {
        self.inner
            .cache
            .auth_cookie
            .read()
            .unwrap()
            .clone()
            .ok_or(Error::Auth(AuthError::NoLogin))
    }

    pub(super) fn user_auth_datasync_id(&self) -> Result<String, Error> {
        self.inner
            .cache
            .auth_cookie
            .read()
            .unwrap()
            .as_ref()
            .and_then(|c| c.user_syncid.as_ref().map(|id| id.to_owned()))
            .ok_or(Error::Auth(AuthError::NoLogin))
    }

    /// Set the user authentication cookie
    ///
    /// The cookie is used for authenticated requests with browser-based clients
    /// (Desktop, DesktopMusic, Mobile).
    ///
    /// **Note:** YouTube rotates cookies every few minutes when using the web application.
    /// Do not use the session you obtained cookies from afterwards or it will
    /// become invalid.
    ///
    /// I recommend to log in using Incognito mode, get the cookies from the devtools
    /// and then close the page.
    pub async fn user_auth_set_cookie<S: Into<String>>(&self, cookie: S) -> Result<(), Error> {
        let cookie = cookie.into();
        if cookie.is_empty() {
            return Err(Error::Auth(AuthError::NoLogin));
        }
        let mut auth_cookie = AuthCookie::new(cookie);
        self.extract_session_headers(&mut auth_cookie).await?;
        {
            let mut c = self.inner.cache.auth_cookie.write().unwrap();
            *c = Some(auth_cookie);
        }
        self.store_cache().await;
        Ok(())
    }

    /// Parse the user authentication cookie from a Netscape HTTP Cookie File
    ///
    /// The cookie is used for authenticated requests with browser-based clients
    /// (Desktop, DesktopMusic, Mobile).
    ///
    /// cookie.txt files can be extracted using browser plugins like
    /// "Get cookies.txt LOCALLY" ([Firefox](https://addons.mozilla.org/de/firefox/addon/get-cookies-txt-locally/))
    /// ([Chromium](https://chromewebstore.google.com/detail/get-cookiestxt-locally/cclelndahbckbenkjhflpdbgdldlbecc)).
    ///
    /// **Note:** YouTube rotates cookies every few minutes when using the web application.
    /// Do not use the session you obtained cookies from afterwards or it will
    /// become invalid.
    ///
    /// I recommend to log in using Incognito mode, obtain the cookies and then close the page.
    pub async fn user_auth_set_cookie_txt(&self, cookies: &str) -> Result<(), Error> {
        let cookie = util::parse_netscape_cookies(cookies, ".youtube.com")?;
        self.user_auth_set_cookie(cookie).await
    }

    /// Remove the user authentication cookie from cache storage
    pub async fn user_auth_remove_cookie(&self) -> Result<(), Error> {
        {
            let mut cookie = self.inner.cache.auth_cookie.write().unwrap();
            if cookie.is_none() {
                return Err(Error::Auth(AuthError::NoLogin));
            }
            *cookie = None;
        }
        self.store_cache().await;
        Ok(())
    }

    /// Resolve the session headers of a caller-owned login cookie (one
    /// request to the YouTube website). Fails with an authentication error
    /// when YouTube does not accept the cookie as logged in, so this also
    /// checks the cookie. Nothing is cached or stored (patch 11).
    pub async fn user_auth_resolve_cookie(
        &self,
        cookie: &UserAuthCookie,
    ) -> Result<UserAuthCookie, Error> {
        let mut resolved = cookie.0.clone();
        self.extract_session_headers(&mut resolved).await?;
        Ok(UserAuthCookie(resolved))
    }

    /// Attempt to fetch the YouTube website with login cookies to check if the user is successfully logged in
    /// and the session is still valid.
    pub async fn user_auth_check_cookie(&self) -> Result<(), Error> {
        let mut cookie = self.user_auth_cookie()?;
        self.extract_session_headers(&mut cookie).await?;
        Ok(())
    }

    /// Since YouTube allows multiple channels/profiles per account, cookie-authenticated requests must include
    /// the X-Goog-AuthUser and X-Goog-PageId headers to specify which account should be used.
    ///
    /// The header values are included in the ytcfg object which is embedded in the html code.
    async fn extract_session_headers(&self, auth_cookie: &mut AuthCookie) -> Result<(), Error> {
        let re_session_id = Regex::new(r#""USER_SESSION_ID":"[\d]+?""#).unwrap();
        let re_sync_id = Regex::new(r#""datasyncId":"([\w|]+?)""#).unwrap();
        let re_session_index = Regex::new(r#""SESSION_INDEX":"([\d]+?)""#).unwrap();

        let req = self
            .inner
            .http
            .get("https://www.youtube.com/results?search_query=")
            .header(header::COOKIE, &auth_cookie.cookie)
            .build()?;
        let html = self.http_request_txt(&req).await?;

        if !re_session_id.is_match(&html) {
            tracing::debug!("session check failed: USER_SESSION_ID not found in reponse");
            return Err(Error::Auth(AuthError::NoLogin));
        }

        let datasync_id =
            util::get_cg_from_regex(&re_sync_id, &html, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("could not find datasyncId on html page".into()),
            ))?;

        // datasyncid is of the form "channel_syncid||user_syncid" for secondary channel
        // and just "user_syncid||" for primary channel.
        let (p1, p2) =
            datasync_id
                .split_once("||")
                .ok_or(Error::Extraction(ExtractionError::InvalidData(
                    "datasyncId does not contain || seperator".into(),
                )))?;
        (auth_cookie.channel_syncid, auth_cookie.user_syncid) = if p2.is_empty() {
            (None, Some(p1.to_owned()))
        } else {
            (Some(p1.to_owned()), Some(p2.to_owned()))
        };

        auth_cookie.session_index = Some(
            util::get_cg_from_regex(&re_session_index, &html, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("could not find SESSION_INDEX on html page".into()),
            ))?,
        );
        Ok(())
    }
}
