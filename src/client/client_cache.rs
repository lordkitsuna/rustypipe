//! What the client keeps between requests and in the cache storage

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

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
    /// Held while the version of a client is fetched, so that only one task does
    pub(super) updating_clients: HashMap<ClientType, AsyncMutex<()>>,
    pub(super) deobf: AsyncRwLock<CacheEntry<DeobfData>>,
    /// Held while the player is fetched and solved, so that only one task does
    pub(super) updating_deobf: AsyncMutex<()>,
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

    /// Keep the session headers that were read again for the client-wide cookie.
    /// Returns whether they changed.
    ///
    /// Does nothing if the user has logged out or in again meanwhile.
    pub(super) fn update_session_headers(&self, checked: AuthCookie) -> bool {
        let mut current = self.auth_cookie.write().expect(LOGIN_LOCK);
        match current.as_mut() {
            Some(cookie) if cookie.cookie == checked.cookie && *cookie != checked => {
                *cookie = checked;
                true
            }
            _ => false,
        }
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
        self.retry_after(time::Duration::hours(delay_h));
    }

    fn retry_after(&mut self, delay: time::Duration) {
        self.retry_at = Some(util::now_sec() + delay);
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

/// How long to wait after the deobfuscation data could not be fetched.
///
/// If the client JS cannot be parsed, an hour, to avoid a flood of error reports.
/// A failed request says nothing about the JS and makes no report: waiting as long
/// would let one lost connection stop playback for an hour.
fn deobf_retry_delay(error: &Error) -> time::Duration {
    match error {
        Error::Http(_) | Error::HttpStatus(..) => time::Duration::minutes(1),
        _ => time::Duration::hours(1),
    }
}

impl RustyPipe {
    /// Get deobfuscation data (either from cache or extracted from YouTube's JavaScript code)
    pub(super) async fn get_deobf_data(&self) -> Result<DeobfData, Error> {
        // The entry itself is not locked during the update: storing the cache
        // (e.g. after a logout) must not wait for it.
        let _updating = self.inner.cache.updating_deobf.lock().await;
        let entry = &self.inner.cache.deobf;

        let current = entry.read().await.clone();
        if let Some(data) = current.get() {
            return Ok(data.clone());
        }
        // Wait after a failed attempt, see `deobf_retry_delay`
        if !current.should_retry() {
            tracing::warn!("could not get new deobf data, falling back to expired cache");
            return current.get_expired().cloned().ok_or(Error::Extraction(
                ExtractionError::Deobfuscation("could not get deobf data".into()),
            ));
        }

        tracing::debug!("getting deobf data");
        let res = match DeobfData::extract(&self.inner.http, self.inner.reporter.as_deref()).await {
            Ok(new_data) => {
                *entry.write().await = CacheEntry::from(new_data.clone());
                Ok(new_data)
            }
            Err(e) => {
                entry.write().await.retry_after(deobf_retry_delay(&e));
                // Try to fall back to expired cache data if available, otherwise return error
                match current.get_expired() {
                    Some(data) => {
                        tracing::warn!(
                            "could not get new deobf data ({e}), falling back to expired cache"
                        );
                        Ok(data.clone())
                    }
                    None => Err(e),
                }
            }
        };
        self.store_cache().await;
        res
    }

    /// Write the current cache data to the storage backend.
    ///
    /// The task goes on if the caller stops waiting: the change is already made in
    /// memory, and a logout that is not written would be undone by the next start.
    pub(super) async fn store_cache(&self) {
        let client = self.clone();
        let stored = tokio::spawn(async move { client.write_cache().await }).await;
        if let Err(e) = stored {
            tracing::error!("Could not store cache. Error: {e}");
        }
    }

    async fn write_cache(&self) {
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
                Ok(data) => {
                    let storage = Arc::clone(storage);
                    let written = tokio::task::spawn_blocking(move || storage.write(&data)).await;
                    if let Err(e) = written {
                        tracing::error!("Could not store cache. Error: {e}");
                    }
                }
                Err(e) => tracing::error!("Could not serialize cache. Error: {}", e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use reqwest::{ClientBuilder, Proxy};

    use crate::cache::CacheStorage;

    use super::*;

    /// Keeps what was written last
    #[derive(Clone, Default)]
    struct MemoryStorage(Arc<Mutex<String>>);

    impl CacheStorage for MemoryStorage {
        fn write(&self, data: &str) {
            data.clone_into(&mut self.0.lock().unwrap());
        }

        fn read(&self) -> Option<String> {
            Some(self.0.lock().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn a_logout_is_stored_if_nobody_waits_for_it() {
        let storage = MemoryStorage::default();
        storage.write(r#"{"auth_cookie":{"cookie":"SID=fake"}}"#);
        let rp = RustyPipe::builder()
            .storage(Box::new(storage.clone()))
            .no_reporter()
            .no_botguard()
            .build()
            .unwrap();

        // The caller gives up while another write is under way
        let storing = rp.inner.cache.storing.lock().await;
        let logout = rp.user_auth_remove_cookie();
        let res = tokio::time::timeout(Duration::from_millis(50), logout).await;
        assert!(res.is_err(), "the logout waits for the other write");
        assert!(!rp.inner.cache.has_auth_cookie(), "logged out in memory");
        drop(storing);

        for _ in 0..500 {
            if !storage.0.lock().unwrap().contains("SID=fake") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the login is still stored");
    }

    /// Nothing listens on port 1 of this machine, so the requests fail at once
    #[tokio::test]
    async fn a_lost_connection_does_not_stop_playback_for_long() {
        let proxy = Proxy::all("http://127.0.0.1:1").unwrap();
        let rp = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .build_with_client(ClientBuilder::new().proxy(proxy))
            .unwrap();
        let error = rp.get_deobf_data().await.unwrap_err();
        assert!(matches!(error, Error::Http(_)), "{error:?}");

        let retry_at = rp.inner.cache.deobf.read().await.retry_at.unwrap();
        let wait = retry_at - OffsetDateTime::now_utc();
        assert!(wait <= time::Duration::minutes(1), "waits {wait}");
    }

    #[test]
    fn an_unreadable_player_is_fetched_again_after_an_hour() {
        let error = Error::Extraction(ExtractionError::Deobfuscation("no sts".into()));
        assert_eq!(deobf_retry_delay(&error), time::Duration::hours(1));
    }
}
