//! The web clients' current versions, read from YouTube's pages

use std::borrow::Cow;

use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::header;

use crate::error::{Error, ExtractionError};
use crate::util;

use super::client_cache::{CacheEntry, ClientData};
use super::client_type::{
    DESKTOP_CLIENT_VERSION, DESKTOP_MUSIC_CLIENT_VERSION, MOBILE_CLIENT_VERSION, MOBILE_UA,
    TV_CLIENT_VERSION, TV_UA,
};
use super::endpoints::{
    CONSENT_COOKIE, YOUTUBE_HOME_URL, YOUTUBE_MOBILE_HOME_URL, YOUTUBE_MUSIC_HOME_URL,
    YOUTUBE_TV_URL,
};
use super::{ClientType, RustyPipe};

static CLIENT_VERSION_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#""INNERTUBE_CONTEXT_CLIENT_VERSION":"([\w\d\._-]+?)""#)
        .expect("the pattern is constant and valid")
});

impl RustyPipe {
    pub(super) async fn extract_client_version(
        &self,
        client_type: ClientType,
    ) -> Result<String, Error> {
        let (sw_url, html_url, origin, ua) = match client_type {
            ClientType::Desktop => (
                Some("https://www.youtube.com/sw.js"),
                "https://www.youtube.com/results?search_query=",
                YOUTUBE_HOME_URL,
                None,
            ),
            ClientType::DesktopMusic => (
                Some("https://music.youtube.com/sw.js"),
                YOUTUBE_MUSIC_HOME_URL,
                YOUTUBE_MUSIC_HOME_URL,
                None,
            ),
            ClientType::Mobile => (
                Some("https://m.youtube.com/sw.js"),
                "https://m.youtube.com/results?search_query=",
                YOUTUBE_MOBILE_HOME_URL,
                Some(MOBILE_UA),
            ),
            ClientType::Tv => (None, YOUTUBE_TV_URL, YOUTUBE_TV_URL, Some(TV_UA)),
            _ => panic!("cannot extract client version for {client_type:?}"),
        };

        let from_swjs = sw_url.map(|sw_url| async move {
            let swjs = self
                .http_request_txt(
                    &self
                        .inner
                        .http
                        .get(sw_url)
                        .header(header::ORIGIN, origin)
                        .header(header::REFERER, origin)
                        .header(header::COOKIE, CONSENT_COOKIE)
                        .build()?,
                )
                .await?;

            util::get_cg_from_regex(&CLIENT_VERSION_REGEX, &swjs, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("Could not find client version in sw.js".into()),
            ))
        });

        let from_html = async {
            let mut builder = self.inner.http.get(html_url);
            if let Some(ua) = ua {
                builder = builder.header(header::USER_AGENT, ua);
            }

            let html = self.http_request_txt(&builder.build()?).await?;

            util::get_cg_from_regex(&CLIENT_VERSION_REGEX, &html, 1).ok_or(Error::Extraction(
                ExtractionError::InvalidData("Could not find client version on html page".into()),
            ))
        };

        if let Some(from_swjs) = from_swjs {
            match from_swjs.await {
                Ok(client_version) => Ok(client_version),
                Err(_) => from_html.await,
            }
        } else {
            from_html.await
        }
    }

    pub(super) async fn get_client_version(&self, client_type: ClientType) -> Cow<'static, str> {
        let entry = &self.inner.cache.clients[&client_type];
        let current = entry.read().await.clone();
        if let Some(cdata) = current.get() {
            return cdata.version.clone().into();
        }

        // Only one task asks YouTube. The entry itself is not locked meanwhile, and
        // others go on with the last known version if there is one.
        let updating = &self.inner.cache.updating_clients[&client_type];
        let _updating = match (updating.try_lock(), current.get_expired()) {
            (Ok(guard), _) => guard,
            (Err(_), Some(cdata)) => return cdata.version.clone().into(),
            (Err(_), None) => updating.lock().await,
        };
        let current = entry.read().await.clone();
        if let Some(cdata) = current.get() {
            return cdata.version.clone().into();
        }

        if current.should_retry() {
            tracing::debug!("getting {client_type:?} client version");
            match self.extract_client_version(client_type).await {
                Ok(version) => {
                    *entry.write().await = CacheEntry::from(ClientData {
                        version: version.clone(),
                    });
                    self.store_cache().await;
                    return version.into();
                }
                Err(e) => {
                    entry.write().await.retry_later(1);
                    self.store_cache().await;
                    tracing::warn!("{e}, falling back to an older {client_type:?} client version");
                }
            }
        } else {
            tracing::warn!("falling back to an older {client_type:?} client version");
        }

        // Yesterday's version is closer to YouTube's than the built-in one
        if let Some(cdata) = current.get_expired() {
            return cdata.version.clone().into();
        }
        match client_type {
            ClientType::Desktop => DESKTOP_CLIENT_VERSION,
            ClientType::DesktopMusic => DESKTOP_MUSIC_CLIENT_VERSION,
            ClientType::Mobile => MOBILE_CLIENT_VERSION,
            ClientType::Tv => TV_CLIENT_VERSION,
            _ => unreachable!("only web clients and the TV client have a version to fetch"),
        }
        .into()
    }
}
