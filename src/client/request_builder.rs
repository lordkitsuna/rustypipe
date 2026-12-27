//! URL and headers of an Innertube request

use std::borrow::Cow;

use reqwest::{header, RequestBuilder};
use sha1::{Digest, Sha1};
use time::OffsetDateTime;

use crate::error::{AuthError, Error};

use super::browser;
use super::client_type::VISIONOS_CLIENT_VERSION;
use super::endpoints::{
    CONSENT_COOKIE, DISABLE_PRETTY_PRINT_PARAMETER, YOUTUBEI_MOBILE_V1_URL, YOUTUBEI_V1_GAPIS_URL,
    YOUTUBEI_V1_URL, YOUTUBE_HOME_URL, YOUTUBE_MOBILE_HOME_URL, YOUTUBE_MUSIC_HOME_URL,
    YOUTUBE_MUSIC_V1_URL, YOUTUBE_TV_URL,
};
use super::{browser_profile, ClientType, RustyPipeQuery};

impl RustyPipeQuery {
    /// Create a new Reqwest HTTP request builder with the URL and headers required
    /// for accessing the YouTube API
    ///
    /// # Parameters
    /// - `ctype`: Client type (`Desktop`, `DesktopMusic`, `Android`, ...)
    /// - `endpoint`: YouTube API endpoint (`https://www.youtube.com/youtubei/v1/<XYZ>?key=...`)
    /// - `visitor_data`: YouTube visitor data ID of the request's context; `None`: that of the query
    pub(super) async fn request_builder(
        &self,
        ctype: ClientType,
        endpoint: &str,
        visitor_data: Option<&str>,
    ) -> Result<RequestBuilder, Error> {
        let mut r = match ctype {
            ClientType::Desktop => {
                return self.desktop_request_builder(endpoint, visitor_data).await
            }
            ClientType::DesktopMusic => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBE_MUSIC_V1_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header(header::ORIGIN, YOUTUBE_MUSIC_HOME_URL)
                .header(header::REFERER, YOUTUBE_MUSIC_HOME_URL)
                .header("X-YouTube-Client-Name", "67")
                .header(
                    "X-YouTube-Client-Version",
                    self.client.get_client_version(ctype).await.into_owned(),
                ),
            ClientType::Mobile => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBEI_MOBILE_V1_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header(header::ORIGIN, YOUTUBE_MOBILE_HOME_URL)
                .header(header::REFERER, YOUTUBE_MOBILE_HOME_URL)
                .header("X-YouTube-Client-Name", "2")
                .header(
                    "X-YouTube-Client-Version",
                    self.client.get_client_version(ctype).await.into_owned(),
                ),
            ClientType::Tv => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBEI_V1_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header(header::ORIGIN, YOUTUBE_HOME_URL)
                .header(header::REFERER, YOUTUBE_TV_URL)
                .header("X-YouTube-Client-Name", "7")
                .header(
                    "X-YouTube-Client-Version",
                    self.client.get_client_version(ctype).await.into_owned(),
                ),
            ClientType::Android => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBEI_V1_GAPIS_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header("X-YouTube-Client-Name", "3")
                .header("X-Goog-Api-Format-Version", "2"),
            ClientType::Ios => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBEI_V1_GAPIS_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header("X-YouTube-Client-Name", "5")
                .header("X-Goog-Api-Format-Version", "2"),
            ClientType::VisionOs => self
                .client
                .inner
                .http
                .post(format!(
                    "{YOUTUBEI_V1_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
                ))
                .header(header::ORIGIN, YOUTUBE_HOME_URL)
                .header("X-YouTube-Client-Name", "101")
                .header("X-YouTube-Client-Version", VISIONOS_CLIENT_VERSION),
        };
        let user_agent = if ctype == ClientType::DesktopMusic && self.opts.auth == Some(true) {
            // The same cookie is sent to youtube.com by the browser of the profile
            Cow::Owned(browser_profile().user_agent.clone())
        } else {
            self.user_agent(ctype)
        };
        r = r
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::USER_AGENT, user_agent.as_ref());
        if let Some(vdata) = visitor_data.or(self.opts.visitor_data.as_deref()) {
            r = r.header("X-Goog-EOM-Visitor-Id", vdata);
        }

        let mut cookie = None;

        if self.opts.auth == Some(true) {
            if ctype.is_web() {
                let auth_cookie = self.web_auth_cookie()?;

                if let Some(auth_header) = Self::sapisidhash_header(&auth_cookie.cookie, ctype) {
                    r = r.header(header::AUTHORIZATION, auth_header);
                }
                if let Some(session_index) = auth_cookie.session_index {
                    r = r.header("X-Goog-AuthUser", session_index);
                }
                if let Some(account_syncid) = auth_cookie.channel_syncid {
                    r = r.header("X-Goog-PageId", account_syncid);
                }
                cookie = Some(auth_cookie.cookie);
            } else if ctype == ClientType::Tv {
                // A per-query cookie replaces every client-wide credential.
                if self.opts.auth_cookie_override.is_some() {
                    return Err(Error::Auth(AuthError::NoLogin));
                }
                let access_token = self.client.user_auth_access_token().await?;
                r = r.header(header::AUTHORIZATION, format!("Bearer {}", access_token));
            }
        }

        if ctype.is_web() {
            r = r.header(header::COOKIE, cookie.as_deref().unwrap_or(CONSENT_COOKIE));
        }

        Ok(r)
    }

    /// A desktop WEB request as the browser of [`browser_profile`] sends it
    /// (header set of capture 2026-12-24).
    async fn desktop_request_builder(
        &self,
        endpoint: &str,
        visitor_data: Option<&str>,
    ) -> Result<RequestBuilder, Error> {
        let profile = browser_profile();
        let auth = match self.opts.auth {
            Some(true) => Some(self.web_auth_cookie()?),
            _ => None,
        };
        let mut r = self
            .client
            .inner
            .http
            .post(format!(
                "{YOUTUBEI_V1_URL}{endpoint}?{DISABLE_PRETTY_PRINT_PARAMETER}"
            ))
            .header(header::ACCEPT, "*/*")
            .header(header::ACCEPT_LANGUAGE, profile.accept_language.as_str());
        if let Some(auth) = &auth {
            let user_id = auth
                .channel_syncid
                .as_deref()
                .or(auth.user_syncid.as_deref());
            let now = OffsetDateTime::now_utc().unix_timestamp();
            if let Some(value) = browser::authorization(&auth.cookie, user_id, now) {
                r = r.header(header::AUTHORIZATION, value);
            }
        }
        r = r
            // The body is compressed in `request_body::add_json_body`
            .header(header::CONTENT_ENCODING, "gzip")
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                auth.as_ref()
                    .map_or(CONSENT_COOKIE, |auth| auth.cookie.as_str()),
            )
            .header("device-memory", profile.device_memory_gb.to_string())
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header("priority", "u=1, i")
            .header(header::REFERER, format!("{YOUTUBE_HOME_URL}/"))
            .header("sec-ch-dpr", profile.pixel_ratio_text());
        for (name, value) in profile.client_hints() {
            r = r.header(name, value);
        }
        r = r
            .header("sec-ch-viewport-width", profile.window_width.to_string())
            .header("sec-fetch-dest", "empty")
            .header("sec-fetch-mode", "same-origin")
            .header("sec-fetch-site", "same-origin")
            .header(header::USER_AGENT, profile.user_agent.as_str());
        if let Some(auth) = &auth {
            r = r.header(
                "X-Goog-AuthUser",
                auth.session_index.as_deref().unwrap_or("0"),
            );
            if let Some(page_id) = &auth.channel_syncid {
                r = r.header("X-Goog-PageId", page_id);
            }
        }
        if let Some(vdata) = visitor_data.or(self.opts.visitor_data.as_deref()) {
            r = r.header("X-Goog-Visitor-Id", vdata);
        }
        Ok(r.header("X-Origin", YOUTUBE_HOME_URL)
            .header(
                "X-Youtube-Bootstrap-Logged-In",
                if auth.is_some() { "true" } else { "false" },
            )
            .header("X-YouTube-Client-Name", "1")
            .header(
                "X-YouTube-Client-Version",
                self.client
                    .get_client_version(ClientType::Desktop)
                    .await
                    .into_owned(),
            ))
    }

    fn sapisidhash_header(cookie: &str, ctype: ClientType) -> Option<String> {
        let sapisid = cookie
            .split(';')
            .find_map(|c| c.trim().strip_prefix("SAPISID="))?;
        let time_now = OffsetDateTime::now_utc().unix_timestamp();
        let mut sapisidhash = Sha1::new();
        sapisidhash.update(time_now.to_string());
        sapisidhash.update(" ");
        sapisidhash.update(sapisid);
        sapisidhash.update(" ");
        sapisidhash.update(match ctype {
            ClientType::DesktopMusic => YOUTUBE_MUSIC_HOME_URL,
            ClientType::Mobile => YOUTUBE_MOBILE_HOME_URL,
            _ => YOUTUBE_HOME_URL,
        });

        let sapisidhash_hex = data_encoding::HEXLOWER.encode(&sapisidhash.finalize());
        Some(format!("SAPISIDHASH {time_now}_{sapisidhash_hex}"))
    }
}
