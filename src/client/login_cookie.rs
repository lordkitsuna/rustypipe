//! Login cookies of the web clients: client-wide, or owned by the caller

use std::fmt;

use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::header;
use serde::{Deserialize, Serialize};

use crate::error::{AuthError, Error, ExtractionError};
use crate::util;

use super::{browser_profile, RustyPipe};

static SESSION_ID_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#""USER_SESSION_ID":"[\d]+?""#).expect("the pattern is constant and valid")
});
static DATASYNC_ID_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#""datasyncId":"([\w|]+?)""#).expect("the pattern is constant and valid")
});
static SESSION_INDEX_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#""SESSION_INDEX":"([\d]+?)""#).expect("the pattern is constant and valid")
});

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AuthCookie {
    pub(super) cookie: String,
    #[serde(alias = "account_syncid", skip_serializing_if = "Option::is_none")]
    pub(super) channel_syncid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) user_syncid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) session_index: Option<String>,
}

/// Without the cookie and the IDs of its account
impl fmt::Debug for AuthCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthCookie")
            .field("cookie_len", &self.cookie.len())
            .field("has_session_headers", &self.session_index.is_some())
            .finish_non_exhaustive()
    }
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

/// The channel ID (of a secondary channel only) and the user ID in a datasync ID.
///
/// The page states `channel||user` for a secondary channel and `user||` for a
/// primary one. An empty ID is refused: visitor data, PO tokens and consistency
/// tokens are kept per ID, so two logins without one would share them.
fn split_datasync_id(datasync_id: &str) -> Option<(Option<String>, String)> {
    match datasync_id.split_once("||")? {
        ("", _) => None,
        (user, "") => Some((None, user.to_owned())),
        (channel, user) => Some((Some(channel.to_owned()), user.to_owned())),
    }
}

/// A YouTube login cookie owned by the caller and attached to individual
/// queries with
/// [`RustyPipeQuery::user_auth_cookie`](super::RustyPipeQuery::user_auth_cookie).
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

impl fmt::Debug for UserAuthCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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
            .auth_cookie()
            .ok_or(Error::Auth(AuthError::NoLogin))
    }

    pub(super) fn user_auth_datasync_id(&self) -> Result<String, Error> {
        self.inner
            .cache
            .auth_cookie()
            .and_then(|cookie| cookie.user_syncid)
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
        self.inner.cache.set_auth_cookie(auth_cookie);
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
        if self.inner.cache.take_auth_cookie().is_none() {
            return Err(Error::Auth(AuthError::NoLogin));
        }
        self.store_cache().await;
        Ok(())
    }

    /// Resolve the session headers of a caller-owned login cookie (one
    /// request to the YouTube website). Fails with an authentication error
    /// when YouTube does not accept the cookie as logged in, so this also
    /// checks the cookie. Nothing is cached or stored.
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
    ///
    /// This also completes a login from the cache of an older version, which did not store the
    /// user ID that PO tokens are made for.
    pub async fn user_auth_check_cookie(&self) -> Result<(), Error> {
        let mut cookie = self.user_auth_cookie()?;
        self.extract_session_headers(&mut cookie).await?;
        if self.inner.cache.update_session_headers(cookie) {
            self.store_cache().await;
        }
        Ok(())
    }

    /// Since YouTube allows multiple channels/profiles per account, cookie-authenticated requests must include
    /// the X-Goog-AuthUser and X-Goog-PageId headers to specify which account should be used.
    ///
    /// The header values are included in the ytcfg object which is embedded in the html code.
    async fn extract_session_headers(&self, auth_cookie: &mut AuthCookie) -> Result<(), Error> {
        let req = self
            .inner
            .http
            .get("https://www.youtube.com/results?search_query=")
            // The browser that also sends the cookie with the API requests
            .header(header::USER_AGENT, browser_profile().user_agent.as_str())
            .header(
                header::ACCEPT_LANGUAGE,
                browser_profile().accept_language.as_str(),
            )
            .header(header::COOKIE, &auth_cookie.cookie)
            .build()?;
        let html = self.http_request_txt(&req).await?;

        if !SESSION_ID_REGEX.is_match(&html) {
            tracing::debug!("session check failed: USER_SESSION_ID not found in reponse");
            return Err(Error::Auth(AuthError::NoLogin));
        }

        let datasync_id =
            util::get_cg_from_regex(&DATASYNC_ID_REGEX, &html, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("could not find datasyncId on html page".into()),
            ))?;

        let no_user = ExtractionError::InvalidData("datasyncId does not name a user".into());
        let (channel_syncid, user_syncid) = split_datasync_id(&datasync_id).ok_or(no_user)?;
        auth_cookie.channel_syncid = channel_syncid;
        auth_cookie.user_syncid = Some(user_syncid);

        auth_cookie.session_index = Some(
            util::get_cg_from_regex(&SESSION_INDEX_REGEX, &html, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("could not find SESSION_INDEX on html page".into()),
            ))?,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Versions 0.9.0 to 0.11.0 stored no user ID
    #[test]
    fn a_checked_cookie_completes_the_login_of_an_old_cache() {
        let rp = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .build()
            .unwrap();
        let cache = &rp.inner.cache;
        let old = r#"{"cookie":"SID=fake","account_syncid":"channel","session_index":"0"}"#;
        cache.set_auth_cookie(serde_json::from_str(old).unwrap());
        assert!(rp.user_auth_datasync_id().is_err(), "unknown at first");

        let mut checked = cache.auth_cookie().unwrap();
        checked.user_syncid = Some("user".to_owned());
        assert!(cache.update_session_headers(checked.clone()));
        assert_eq!(rp.user_auth_datasync_id().unwrap(), "user");
        assert!(
            !cache.update_session_headers(checked.clone()),
            "nothing new to store"
        );

        // The answer to an old check changes no other login
        cache.set_auth_cookie(AuthCookie::new("SID=other".to_owned()));
        assert!(!cache.update_session_headers(checked.clone()));
        assert!(rp.user_auth_datasync_id().is_err(), "the other login");
        cache.take_auth_cookie();
        assert!(!cache.update_session_headers(checked));
        assert!(!cache.has_auth_cookie(), "logged out");
    }

    #[test]
    fn a_datasync_id_names_a_user() {
        assert_eq!(split_datasync_id("user||"), Some((None, "user".to_owned())));
        assert_eq!(
            split_datasync_id("channel||user"),
            Some((Some("channel".to_owned()), "user".to_owned()))
        );
        for id in ["||", "||user", "user", ""] {
            assert_eq!(split_datasync_id(id), None, "`{id}`");
        }
    }
}
