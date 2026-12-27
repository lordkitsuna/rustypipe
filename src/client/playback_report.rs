//! Playback reports, as the desktop web player sends them

use std::borrow::Cow;

use reqwest::{header, Response};

use crate::error::Error;

use super::endpoints::{CONSENT_COOKIE, YOUTUBE_HOME_URL};
use super::{browser_profile, ClientType, RustyPipeQuery};

impl RustyPipeQuery {
    /// Sends one playback report: `url` is a
    /// [`crate::model::PlaybackTracking`] URL with the player's report
    /// parameters added. A GET from the desktop browser of
    /// [`browser_profile`], with this query's login cookie when it is
    /// authenticated. Only `youtube.com` hosts are accepted, so the cookie
    /// never goes anywhere else.
    ///
    /// The error never contains the URL (its query carries signed ids).
    pub async fn send_playback_report(&self, url: &str, video_id: &str) -> Result<(), Error> {
        let mut parsed = reqwest::Url::parse(url)
            .map_err(|_| Error::Other(Cow::Borrowed("playback report URL does not parse")))?;
        let host_ok = parsed.scheme() == "https"
            && parsed
                .host_str()
                .is_some_and(|host| host == "youtube.com" || host.ends_with(".youtube.com"));
        if !host_ok {
            return Err(Error::Other(Cow::Borrowed(
                "playback report URL is not a youtube.com URL",
            )));
        }
        let profile = browser_profile();
        let client_version = self
            .client
            .get_client_version(ClientType::Desktop)
            .await
            .into_owned();
        // The page's own identity fields, unless the URL carries them.
        let language = profile
            .accept_language
            .split([',', ';'])
            .next()
            .unwrap_or("en-US")
            .trim()
            .to_owned();
        let region = language.split('-').nth(1).unwrap_or("US").to_owned();
        let identity = [
            ("c", "WEB".to_owned()),
            ("cver", client_version.clone()),
            ("cplayer", "UNIPLAYER".to_owned()),
            ("cbr", "Chrome".to_owned()),
            ("cbrver", profile.ua_version().to_owned()),
            ("cos", "X11".to_owned()),
            ("cplatform", "DESKTOP".to_owned()),
            ("hl", language.replace('-', "_")),
            ("cr", region),
        ];
        let present: Vec<String> = parsed
            .query_pairs()
            .map(|(name, _)| name.into_owned())
            .collect();
        {
            let mut query = parsed.query_pairs_mut();
            for (name, value) in &identity {
                if !present.iter().any(|have| have == name) {
                    query.append_pair(name, value);
                }
            }
        }
        let auth = match self.opts.auth {
            Some(true) => Some(self.web_auth_cookie()?),
            _ => None,
        };
        let mut r = self
            .client
            .inner
            .http
            .get(parsed)
            .header(header::ACCEPT, "*/*")
            .header(header::ACCEPT_LANGUAGE, profile.accept_language.as_str())
            .header(
                header::COOKIE,
                auth.as_ref()
                    .map_or(CONSENT_COOKIE, |auth| auth.cookie.as_str()),
            )
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header("priority", "u=1, i")
            .header(
                header::REFERER,
                format!("{YOUTUBE_HOME_URL}/watch?v={video_id}"),
            );
        for (name, value) in profile.client_hints() {
            r = r.header(name, value);
        }
        r = r
            .header("sec-fetch-dest", "empty")
            .header("sec-fetch-mode", "cors")
            .header("sec-fetch-site", "same-origin")
            .header(header::USER_AGENT, profile.user_agent.as_str());
        if let Some(auth) = &auth {
            r = r.header(
                "X-Goog-AuthUser",
                auth.session_index.as_deref().unwrap_or("0"),
            );
        }
        if let Some(vdata) = self.opts.visitor_data.as_deref() {
            r = r.header("X-Goog-Visitor-Id", vdata);
        }
        let request = r
            .header("X-YouTube-Client-Name", "1")
            .header("X-YouTube-Client-Version", client_version)
            .build()
            .map_err(|_| Error::Http(Cow::Borrowed("playback report request failed")))?;
        report_result(self.client.http_request_estatus(&request).await)
    }
}

/// Whether a report has arrived. A redirect is not followed, so it has not.
pub(super) fn report_result(answer: Result<Response, Error>) -> Result<(), Error> {
    // reqwest's error text names the URL: keep only the kind.
    match answer {
        Ok(response) if response.status().is_success() => Ok(()),
        Ok(response) => Err(Error::HttpStatus(
            response.status().as_u16(),
            Cow::default(),
        )),
        Err(Error::HttpStatus(code, _)) => Err(Error::HttpStatus(code, Cow::default())),
        Err(Error::Http(_)) => Err(Error::Http(Cow::Borrowed("playback report request failed"))),
        Err(other) => Err(other),
    }
}
