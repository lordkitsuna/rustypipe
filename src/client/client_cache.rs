//! What the client keeps between requests and in the cache storage

use std::collections::HashMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::RwLock as AsyncRwLock;

use crate::deobfuscate::DeobfData;
use crate::error::{Error, ExtractionError};
use crate::util;

use super::login_cookie::AuthCookie;
use super::oauth::OauthToken;
use super::{ClientType, RustyPipe};

/// Why the locks of the logins are never poisoned
const LOGIN_LOCK: &str = "a login is only copied, replaced or taken under its lock";

#[derive(Debug)]
pub(super) struct CacheHolder {
    pub(super) clients: HashMap<ClientType, AsyncRwLock<CacheEntry<ClientData>>>,
    pub(super) deobf: AsyncRwLock<CacheEntry<DeobfData>>,
    pub(super) oauth_token: RwLock<Option<OauthToken>>,
    pub(super) auth_cookie: RwLock<Option<AuthCookie>>,
    /// Held while the cache is written to the storage
    pub(super) storing: AsyncMutex<()>,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CacheData {
    pub(super) clients: HashMap<ClientType, CacheEntry<ClientData>>,
    pub(super) deobf: CacheEntry<DeobfData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) oauth_token: Option<OauthToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) auth_cookie: Option<AuthCookie>,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CacheEntry<T> {
    #[serde(
        with = "time::serde::rfc3339::option",
        skip_serializing_if = "Option::is_none"
    )]
    last_update: Option<OffsetDateTime>,
    /// If the entry failed to update, wait until this time before retrying
    #[serde(
        with = "time::serde::rfc3339::option",
        skip_serializing_if = "Option::is_none"
    )]
    retry_at: Option<OffsetDateTime>,
    /// RustyPipe version that failed to updated the entry
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_version: Option<String>,
    data: Option<T>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct ClientData {
    pub version: String,
}

impl CacheHolder {
    /// A copy of the client-wide OAuth login
    pub(super) fn oauth_token(&self) -> Option<OauthToken> {
        self.oauth_token.read().expect(LOGIN_LOCK).clone()
    }

    pub(super) fn has_oauth_token(&self) -> bool {
        self.oauth_token.read().expect(LOGIN_LOCK).is_some()
    }

    pub(super) fn set_oauth_token(&self, token: OauthToken) {
        *self.oauth_token.write().expect(LOGIN_LOCK) = Some(token);
    }

    /// Replace the OAuth login that has the refresh token `refresh_token`.
    ///
    /// Does nothing if the user has logged out or in again since that token was
    /// read: the answer to a request made with it is then out of date.
    pub(super) fn replace_oauth_token(&self, refresh_token: &str, new: Option<OauthToken>) {
        let mut current = self.oauth_token.write().expect(LOGIN_LOCK);
        if current
            .as_ref()
            .is_some_and(|token| token.refresh_token == refresh_token)
        {
            *current = new;
        }
    }

    /// A copy of the client-wide login cookie
    pub(super) fn auth_cookie(&self) -> Option<AuthCookie> {
        self.auth_cookie.read().expect(LOGIN_LOCK).clone()
    }

    pub(super) fn has_auth_cookie(&self) -> bool {
        self.auth_cookie.read().expect(LOGIN_LOCK).is_some()
    }

    pub(super) fn set_auth_cookie(&self, cookie: AuthCookie) {
        *self.auth_cookie.write().expect(LOGIN_LOCK) = Some(cookie);
    }

    /// Remove the client-wide login cookie and return it
    pub(super) fn take_auth_cookie(&self) -> Option<AuthCookie> {
        self.auth_cookie.write().expect(LOGIN_LOCK).take()
    }
}

impl<T> CacheEntry<T> {
    /// Get the content of the cache if it is still fresh
    pub(super) fn get(&self) -> Option<&T> {
        self.data.as_ref().filter(|_| {
            self.last_update.unwrap_or(OffsetDateTime::UNIX_EPOCH)
                > (OffsetDateTime::now_utc() - time::Duration::days(1))
        })
    }

    /// Get the content of the cache, even if it is expired
    pub(super) fn get_expired(&self) -> Option<&T> {
        self.data.as_ref()
    }

    fn is_none(&self) -> bool {
        self.data.is_none()
    }

    /// Retry updating a cache entry only after a delay or a RustyPipe update
    pub(super) fn should_retry(&self) -> bool {
        self.retry_at
            .map(|d| OffsetDateTime::now_utc() > d)
            .unwrap_or(true)
            || self
                .failed_version
                .as_deref()
                .map(|v| crate::VERSION != v)
                .unwrap_or(true)
    }

    pub(super) fn retry_later(&mut self, delay_h: i64) {
        self.retry_at = Some(util::now_sec() + time::Duration::hours(delay_h));
        self.failed_version = Some(crate::VERSION.to_owned());
    }
}

impl<T> From<T> for CacheEntry<T> {
    fn from(f: T) -> Self {
        Self {
            last_update: Some(util::now_sec()),
            retry_at: None,
            failed_version: None,
            data: Some(f),
        }
    }
}

impl RustyPipe {
    /// Get deobfuscation data (either from cache or extracted from YouTube's JavaScript code)
    pub(super) async fn get_deobf_data(&self) -> Result<DeobfData, Error> {
        // Write lock here to prevent concurrent tasks from fetching the same data
        let mut deobf_data = self.inner.cache.deobf.write().await;

        match deobf_data.get() {
            Some(deobf_data) => Ok(deobf_data.clone()),
            None => {
                // Only attempt to fetch deobf data every 24 hours to avoid a flood of error reports
                // if the client JS cannot be parsed
                if deobf_data.should_retry() {
                    tracing::debug!("getting deobf data");

                    match DeobfData::extract(&self.inner.http, self.inner.reporter.as_deref()).await
                    {
                        Ok(new_data) => {
                            // Write new data to the cache
                            *deobf_data = CacheEntry::from(new_data.clone());
                            drop(deobf_data);
                            self.store_cache().await;
                            Ok(new_data)
                        }
                        Err(e) => {
                            // Try to fall back to expired cache data if available, otherwise return error
                            deobf_data.retry_later(24);
                            let res = match deobf_data.get_expired() {
                                Some(d) => {
                                    tracing::warn!("could not get new deobf data ({e}), falling back to expired cache");
                                    Ok(d.clone())
                                }
                                None => Err(e),
                            };
                            drop(deobf_data);
                            self.store_cache().await;
                            res
                        }
                    }
                } else {
                    match deobf_data.get_expired() {
                        Some(d) => {
                            tracing::warn!(
                                "could not get new deobf data, falling back to expired cache"
                            );
                            Ok(d.clone())
                        }
                        None => Err(Error::Extraction(ExtractionError::Deobfuscation(
                            "could not get deobf data".into(),
                        ))),
                    }
                }
            }
        }
    }

    /// Write the current cache data to the storage backend.
    pub(super) async fn store_cache(&self) {
        // One at a time, from reading the data to writing it: otherwise an older
        // state could be written last, or two writes mix in one file.
        let _storing = self.inner.cache.storing.lock().await;
        let mut cache_clients = HashMap::new();
        for (c, lk) in &self.inner.cache.clients {
            let v = lk.read().await.clone();
            if !v.is_none() {
                cache_clients.insert(*c, v);
            }
        }

        if let Some(storage) = &self.inner.storage {
            let cdata = CacheData {
                clients: cache_clients,
                deobf: self.inner.cache.deobf.read().await.clone(),
                oauth_token: self.inner.cache.oauth_token(),
                auth_cookie: self.inner.cache.auth_cookie(),
            };

            match serde_json::to_string(&cdata) {
                Ok(data) => storage.write(&data),
                Err(e) => tracing::error!("Could not serialize cache. Error: {}", e),
            }
        }
    }
}
