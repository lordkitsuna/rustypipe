//! Cache for YouTube visitor data IDs

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use once_cell::sync::Lazy;
use rand::Rng;
use regex::Regex;
use reqwest::{header, Client};
use time::{Duration, OffsetDateTime};
use tokio::task::JoinHandle;

use crate::client::{PoToken, CONSENT_COOKIE, YOUTUBE_MUSIC_HOME_URL};
use crate::error::{Error, ExtractionError};
use crate::util;

/// Maximum number of session PO tokens in the cache
///
/// Tokens are also stored for visitor data IDs which were set by the user and are not part of
/// the cache, so their number is not limited by the number of cached IDs.
const MAX_SESSION_PO_TOKENS: usize = 100;

const LOCK_MSG: &str = "no code panics while holding this lock";

/// To increase privacy and possibly circumvent rate limits, RustyPipe uses multiple
/// visitor data IDs. These are held in this cache object.
///
/// On instantiation, the cache is empty, so for the first requests new visitor data IDs
/// have to be requested. For subsequent requests a random ID from the cache is picked.
/// After req_limit requests, a new token is requested asynchronously and added to the cache
/// to prevent the IDs from being overused.
///
/// The cache's maximum size is limited. If more IDs are added, the oldest ones are evicted.
///
/// The IDs identify a visitor, so they are not logged.
#[derive(Clone)]
pub struct VisitorDataCache {
    inner: Arc<VisitorDataCacheRef>,
}

struct VisitorDataCacheRef {
    req_counter: AtomicU32,
    visitor_data: RwLock<Vec<String>>,
    session_potoken: RwLock<HashMap<String, PoToken>>,
    /// Task which fetches a new visitor data ID in the background
    refresh_task: Mutex<Option<JoinHandle<()>>>,
    http: Client,
    /// Number of requests after which a new token is requested
    req_limit: u32,
    /// Maximum size of the cache
    max_size: usize,
}

impl Drop for VisitorDataCacheRef {
    fn drop(&mut self) {
        // With a poisoned lock the task is left to end on its own (limited by the HTTP timeout)
        if let Ok(Some(task)) = self.refresh_task.get_mut().map(Option::take) {
            task.abort();
        }
    }
}

static VISITOR_DATA_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#""visitorData":"([\w\d_\-%]+?)""#).expect("valid pattern"));

impl VisitorDataCacheRef {
    /// Store a new visitor data ID, evicting the oldest ones if the cache is full
    fn add(&self, visitor_data: String) {
        self.req_counter.store(0, Ordering::Relaxed);

        let mut vds = self.visitor_data.write().expect(LOCK_MSG);
        let n_evict = (vds.len() + 1).saturating_sub(self.max_size).min(vds.len());
        if n_evict > 0 {
            let mut pots = self.session_potoken.write().expect(LOCK_MSG);
            for evicted in vds.drain(..n_evict) {
                pots.remove(&evicted);
            }
            tracing::debug!("{n_evict} visitor data removed from cache");
        }
        vds.push(visitor_data);
        tracing::debug!("visitor data added to cache ({} ids)", vds.len());
    }
}

impl VisitorDataCache {
    pub fn new(http: Client, req_limit: u32, max_size: usize) -> Self {
        Self {
            inner: VisitorDataCacheRef {
                req_counter: Default::default(),
                visitor_data: Default::default(),
                session_potoken: Default::default(),
                refresh_task: Default::default(),
                http,
                req_limit,
                max_size,
            }
            .into(),
        }
    }

    /// Fetch a new visitor data ID from YouTube
    async fn fetch_visitor_data(http: &Client) -> Result<String, Error> {
        tracing::debug!("getting YT visitor data");
        let resp = http
            .get(YOUTUBE_MUSIC_HOME_URL)
            .header(header::ORIGIN, YOUTUBE_MUSIC_HOME_URL)
            .header(header::REFERER, YOUTUBE_MUSIC_HOME_URL)
            .header(header::COOKIE, CONSENT_COOKIE)
            .send()
            .await?;

        let vdata = resp
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find_map(|c| {
                if let Ok(cookie) = c.to_str() {
                    if let Some(after) = cookie.strip_prefix("__Secure-YEC=") {
                        return after
                            .split_once(';')
                            .map(|s| s.0.to_owned())
                            .filter(|s| !s.is_empty());
                    }
                }
                None
            });

        match vdata {
            Some(vdata) => Ok(vdata),
            None => {
                if resp.status().is_success() {
                    // Extract visitor data from html
                    let html = resp.text().await?;

                    util::get_cg_from_regex(&VISITOR_DATA_REGEX, &html, 1).ok_or(Error::Extraction(
                        ExtractionError::InvalidData(
                            "Could not find visitor data on html page".into(),
                        ),
                    ))
                } else {
                    Err(Error::Extraction(ExtractionError::InvalidData(
                        format!("Could not get visitor data, status: {}", resp.status()).into(),
                    )))
                }
            }
        }
    }

    /// Fetch a new visitor data ID and store it in the cache
    pub async fn new_visitor_data(&self) -> Result<String, Error> {
        let vd = Self::fetch_visitor_data(&self.inner.http).await?;
        self.inner.add(vd.clone());
        Ok(vd)
    }

    /// Get a visitor data ID from the cache
    pub async fn get(&self) -> Result<String, Error> {
        // Request a new visitor data ID in the background after a set number of requests
        if self.inner.req_counter.fetch_add(1, Ordering::Relaxed) >= self.inner.req_limit {
            self.start_refresh();
        }

        {
            let vds = self.inner.visitor_data.read().expect(LOCK_MSG);
            if !vds.is_empty() {
                let i = rand::rng().random_range(0..vds.len());
                tracing::debug!(
                    "visitor data picked from cache ({} of {})",
                    i + 1,
                    vds.len()
                );
                return Ok(vds[i].clone());
            }
        }
        // Fetch new visitor data if the cache is empty
        self.new_visitor_data().await
    }

    /// Fetch a new visitor data ID in the background, unless this is already happening
    fn start_refresh(&self) {
        let mut refresh_task = self.inner.refresh_task.lock().expect(LOCK_MSG);
        if refresh_task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        // Also if the fetch fails, the next one is only started after another req_limit requests
        self.inner.req_counter.store(0, Ordering::Relaxed);

        // The task must not keep the cache alive, which aborts it when dropped
        let cache = Arc::downgrade(&self.inner);
        let http = self.inner.http.clone();
        *refresh_task = Some(tokio::spawn(async move {
            match Self::fetch_visitor_data(&http).await {
                Ok(vd) => {
                    if let Some(cache) = cache.upgrade() {
                        cache.add(vd);
                    }
                }
                Err(e) => tracing::warn!("could not refresh visitor data: {e}"),
            }
        }));
    }

    /// Remove a visitor data ID from the cache.
    ///
    /// This also removes the PO token associated with that ID.
    pub fn remove(&self, visitor_data: &str) {
        let mut vds = self.inner.visitor_data.write().expect(LOCK_MSG);
        if let Some(i) = vds.iter().position(|x| x == visitor_data) {
            vds.remove(i);
            let mut pots = self.inner.session_potoken.write().expect(LOCK_MSG);
            pots.remove(visitor_data);
            tracing::debug!("visitor data removed from cache");
        }
    }

    /// Store a session PO token in the cache
    pub fn store_pot(&self, visitor_data: &str, po_token: PoToken) {
        let now = OffsetDateTime::now_utc();
        let mut pots = self.inner.session_potoken.write().expect(LOCK_MSG);
        pots.retain(|_, pot| pot.valid_until > now);
        if pots.len() >= MAX_SESSION_PO_TOKENS && !pots.contains_key(visitor_data) {
            let first_to_expire = pots
                .iter()
                .min_by_key(|(_, pot)| pot.valid_until)
                .map(|(vd, _)| vd.clone());
            if let Some(vd) = first_to_expire {
                pots.remove(&vd);
            }
        }
        pots.insert(visitor_data.to_owned(), po_token);
    }

    /// Get a session PO token from the cache
    pub fn get_pot(&self, visitor_data: &str) -> Option<PoToken> {
        let pots = self.inner.session_potoken.read().expect(LOCK_MSG);
        if let Some(entry) = pots.get(visitor_data) {
            if entry.valid_until > OffsetDateTime::now_utc() + Duration::minutes(10) {
                return Some(entry.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration as StdDuration;

    use crate::client::DEFAULT_UA;

    use super::*;

    use tracing_test::traced_test;

    fn po_token(valid_until: OffsetDateTime) -> PoToken {
        PoToken {
            po_token: "pot".to_owned(),
            valid_until,
        }
    }

    #[test]
    fn evict_oldest() {
        let cache = VisitorDataCache::new(Client::new(), 2, 2);
        let valid_until = OffsetDateTime::now_utc() + Duration::hours(1);

        cache.inner.add("v1".to_owned());
        cache.store_pot("v1", po_token(valid_until));
        cache.inner.add("v2".to_owned());
        assert!(cache.get_pot("v1").is_some(), "PO token of v1 is missing");

        cache.inner.add("v3".to_owned());
        assert_eq!(*cache.inner.visitor_data.read().unwrap(), ["v2", "v3"]);
        assert_eq!(cache.get_pot("v1"), None);
    }

    #[test]
    fn limit_po_tokens() {
        let cache = VisitorDataCache::new(Client::new(), 2, 2);
        let now = OffsetDateTime::now_utc();

        // Expired tokens are dropped when the next one is stored
        cache.store_pot("expired", po_token(now - Duration::hours(1)));
        cache.store_pot("first", po_token(now + Duration::hours(1)));
        assert_eq!(cache.inner.session_potoken.read().unwrap().len(), 1);

        for i in 0..MAX_SESSION_PO_TOKENS {
            cache.store_pot(&format!("v{i}"), po_token(now + Duration::hours(2)));
        }
        assert_eq!(
            cache.inner.session_potoken.read().unwrap().len(),
            MAX_SESSION_PO_TOKENS
        );
        assert_eq!(cache.get_pot("first"), None);
    }

    #[tokio::test]
    #[traced_test]
    #[ignore = "talks to YouTube"]
    async fn get_visitor_data() {
        let cache = VisitorDataCache::new(
            Client::builder().user_agent(DEFAULT_UA).build().unwrap(),
            2,
            2,
        );
        // Get initial visitor data
        let v1 = cache.get().await.unwrap();

        // Run as many request as necessary to fetch second visitor data
        for _ in 0..=cache.inner.req_limit {
            let got = cache.get().await.unwrap();
            assert_eq!(got, v1);
        }

        // Second visitor data does not arrive instantly, request immediately after returns the first data
        let vds_len = cache.inner.visitor_data.read().unwrap().len();
        assert_eq!(vds_len, 1);

        // Wait for the second visitor data to arrive
        tokio::time::sleep(StdDuration::from_millis(1000)).await;
        let vds_len = cache.inner.visitor_data.read().unwrap().len();
        assert_eq!(vds_len, 2);
    }

    #[tokio::test]
    #[traced_test]
    #[ignore = "talks to YouTube"]
    async fn cache_potoken() {
        let cache = VisitorDataCache::new(
            Client::builder().user_agent(DEFAULT_UA).build().unwrap(),
            1,
            2,
        );
        let v1 = cache.get().await.unwrap();
        let pot1 = PoToken {
            po_token: "pot1".to_owned(),
            valid_until: OffsetDateTime::now_utc() + Duration::hours(1),
        };
        cache.store_pot(&v1, pot1.clone());
        assert_eq!(cache.get_pot(&v1).unwrap(), pot1);

        for _ in 0..4 {
            cache.get().await.unwrap();
        }

        for _ in 0..3 {
            tokio::time::sleep(StdDuration::from_millis(1000)).await;
            {
                let vd = cache.inner.visitor_data.read().unwrap();
                if !vd.contains(&v1) {
                    break;
                }
            }
        }
        {
            let vd = cache.inner.visitor_data.read().unwrap();
            assert!(!vd.contains(&v1), "first token still present");
        }

        assert_eq!(cache.get_pot(&v1), None);
    }
}
