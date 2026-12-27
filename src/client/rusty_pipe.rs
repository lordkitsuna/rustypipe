//! The [`RustyPipe`] client and its plain HTTP requests

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, Request, Response, StatusCode};

use crate::cache::CacheStorage;
use crate::error::Error;
use crate::report::Reporter;
use crate::util;
use crate::util::VisitorDataCache;

use super::client_cache::CacheHolder;
use super::consistency::ConsistencyTokens;
use super::po_token::BotguardCfg;
use super::query::RustyPipeOpts;
use super::response;
use super::{RustyPipeBuilder, RustyPipeQuery};

/// The RustyPipe client used to access YouTube's API
///
/// RustyPipe uses an [`Arc`] internally, so if you are using the client
/// at multiple locations, you can just clone it. Note that query options
/// (lang/country/report/visitor data) are not shared between clones.
#[derive(Clone)]
pub struct RustyPipe {
    pub(super) inner: Arc<RustyPipeRef>,
}

pub(super) struct RustyPipeRef {
    pub(super) http: Client,
    pub(super) storage: Option<Arc<dyn CacheStorage>>,
    pub(super) reporter: Option<Box<dyn Reporter>>,
    pub(super) n_http_retries: u32,
    pub(super) cache: CacheHolder,
    pub(super) default_opts: RustyPipeOpts,
    pub(super) user_agent: Cow<'static, str>,
    pub(super) visitor_data_cache: VisitorDataCache,
    pub(super) consistency_tokens: ConsistencyTokens,
    pub(super) botguard: Option<BotguardCfg>,
}

impl Default for RustyPipe {
    fn default() -> Self {
        Self::new()
    }
}

impl RustyPipe {
    /// Create a new RustyPipe instance with default settings.
    ///
    /// To create an instance with custom options, use [`RustyPipeBuilder`] instead.
    ///
    /// # Panics
    ///
    /// Panics if the HTTP client cannot be set up (e.g. no TLS backend). Use
    /// [`RustyPipeBuilder::build`] to handle that error.
    #[must_use]
    pub fn new() -> Self {
        RustyPipeBuilder::new()
            .build()
            .expect("the default HTTP client can be set up")
    }

    /// Create a new [`RustyPipeBuilder`]
    ///
    /// This is the same as [`RustyPipeBuilder::new`]
    #[must_use]
    pub fn builder() -> RustyPipeBuilder {
        RustyPipeBuilder::new()
    }

    /// Create a new [`RustyPipeQuery`] to run an API request
    #[must_use]
    pub fn query(&self) -> RustyPipeQuery {
        RustyPipeQuery {
            client: self.clone(),
            opts: self.inner.default_opts.clone(),
        }
    }

    /// Execute the given http request and repeat it after a timeout.
    pub(super) async fn http_request_after_timeouts(
        &self,
        request: &Request,
    ) -> Result<Response, reqwest::Error> {
        self.http_request_retrying(request, |_| false).await
    }

    /// Execute the given http request and repeat it after a timeout, a server
    /// error or too many requests.
    async fn http_request(&self, request: &Request) -> Result<Response, reqwest::Error> {
        self.http_request_retrying(request, |status| {
            status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS
        })
        .await
    }

    async fn http_request_retrying(
        &self,
        request: &Request,
        is_recoverable: impl Fn(StatusCode) -> bool,
    ) -> Result<Response, reqwest::Error> {
        let mut n_retries = 0;
        loop {
            let request = request
                .try_clone()
                .expect("the body is in memory, not a stream");
            let res = self.inner.http.execute(request).await;
            let reason = match &res {
                Ok(resp) if is_recoverable(resp.status()) => resp.status().to_string(),
                Err(e) if e.is_timeout() => "timeout".to_owned(),
                _ => return res,
            };
            if n_retries >= self.inner.n_http_retries {
                return res;
            }
            retry_pause(n_retries, &reason).await;
            n_retries += 1;
        }
    }

    /// Execute the given http request, returning an error in case of a
    /// non-successful status code. Redirects are not followed, but returned.
    pub(super) async fn http_request_estatus(&self, request: &Request) -> Result<Response, Error> {
        let res = self.http_request(request).await?;
        let status = res.status();

        if status.is_client_error() || status.is_server_error() {
            let error_msg = if let Ok(body) = util::read_text(res).await {
                serde_json::from_str::<response::ErrorResponse>(&body)
                    .map(|r| Cow::from(r.error.message))
                    .ok()
            } else {
                None
            }
            .unwrap_or_default();
            Err(Error::HttpStatus(status.into(), error_msg))
        } else {
            Ok(res)
        }
    }

    /// Execute the given http request, returning the response body as a string.
    ///
    /// Also repeated if the body does not arrive completely.
    pub(super) async fn http_request_txt(&self, request: &Request) -> Result<String, Error> {
        let mut n_retries = 0;
        loop {
            let response = self.http_request_estatus(request).await?;
            match util::read_text(response).await {
                Err(Error::Http(reason)) if n_retries < self.inner.n_http_retries => {
                    retry_pause(n_retries, &reason).await;
                    n_retries += 1;
                }
                res => return res,
            }
        }
    }

    /// Get the version string (e.g. `rustypipe-botguard 0.1.1`) of the used botguard binary
    pub async fn version_botguard(&self) -> Option<String> {
        self.inner.botguard.as_ref().map(|bg| bg.version.to_owned())
    }
}

/// Wait before a request is repeated, longer each time
pub(super) async fn retry_pause(n_past_retries: u32, reason: &str) {
    let ms = util::retry_delay(n_past_retries, 1000, 60000, 3);
    tracing::warn!(
        "Retry attempt #{}. Error: {reason}. Waiting {ms} ms",
        n_past_retries + 1
    );
    tokio::time::sleep(Duration::from_millis(ms.into())).await;
}
