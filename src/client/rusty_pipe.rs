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
    pub(super) storage: Option<Box<dyn CacheStorage>>,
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

    /// Execute the given http request.
    async fn http_request(&self, request: &Request) -> Result<Response, reqwest::Error> {
        let mut last_resp = None;
        for n in 0..=self.inner.n_http_retries {
            let request = request
                .try_clone()
                .expect("the body is in memory, not a stream");
            let resp = self.inner.http.execute(request).await;

            let err = match resp {
                Ok(resp) => {
                    let status = resp.status();
                    // Immediately return in case of success or unrecoverable status code
                    if status.is_success()
                        || (!status.is_server_error() && status != StatusCode::TOO_MANY_REQUESTS)
                    {
                        return Ok(resp);
                    }
                    last_resp = Some(Ok(resp));
                    status.to_string()
                }
                Err(e) => {
                    // Retry in case of a timeout error
                    if !e.is_timeout() {
                        return Err(e);
                    }
                    last_resp = Some(Err(e));
                    "timeout".to_string()
                }
            };

            // Retry in case of a recoverable status code (server err, too many requests)
            if n != self.inner.n_http_retries {
                let ms = util::retry_delay(n, 1000, 60000, 3);
                tracing::warn!(
                    "Retry attempt #{}. Error: {}. Waiting {} ms",
                    n + 1,
                    err,
                    ms
                );
                tokio::time::sleep(Duration::from_millis(ms.into())).await;
            }
        }
        last_resp.expect("the loop runs at least once")
    }

    /// Execute the given http request, returning an error in case of a
    /// non-successful status code.
    pub(super) async fn http_request_estatus(&self, request: &Request) -> Result<Response, Error> {
        let res = self.http_request(request).await?;
        let status = res.status();

        if status.is_client_error() || status.is_server_error() {
            let error_msg = if let Ok(body) = res.text().await {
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
    pub(super) async fn http_request_txt(&self, request: &Request) -> Result<String, Error> {
        Ok(self.http_request_estatus(request).await?.text().await?)
    }

    /// Get the version string (e.g. `rustypipe-botguard 0.1.1`) of the used botguard binary
    pub async fn version_botguard(&self) -> Option<String> {
        self.inner.botguard.as_ref().map(|bg| bg.version.to_owned())
    }
}
