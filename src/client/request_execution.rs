//! Sending Innertube requests: retries, mapping and error reports

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Debug;

use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::header::{self, HeaderMap};
use reqwest::{Request, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use time::UtcOffset;

use crate::error::{AuthError, Error, ExtractionError};
use crate::param::Language;
use crate::report::{HTTPRequest, Level, Report};
use crate::serializer::MapResult;
use crate::util;

use super::request_body;
use super::request_context::QBody;
use super::response;
use super::rusty_pipe::retry_pause;
use super::{ClientType, MapRespCtx, MapRespOptions, MapResponse, RustyPipeQuery, WebPage};

/// Result of a YouTube HTTP request
struct RequestResult<T> {
    /// Result of the deserialiation/mapping
    res: Result<MapResult<T>, Error>,
    status: StatusCode,
    body: String,
    visitor_data: String,
    request: Request,
}

/// Headers that name a login or a visitor; reports state only that they were sent
const SECRET_HEADERS: [&str; 4] = [
    "authorization",
    "x-goog-eom-visitor-id",
    "x-goog-pageid",
    "x-goog-visitor-id",
];

/// The same, tokens made for them and the DRM session, as fields of the request body
static SECRET_FIELDS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r#""(visitorData|poToken|encryptedTokenJarContents|sessionId|licenseRequest|drmParams)""#,
        r#":"(?:[^"\\]|\\.)*""#,
    ))
    .expect("the pattern is constant and valid")
});

/// The headers of a request for a report, without secrets
fn redacted_headers(headers: &HeaderMap) -> BTreeMap<&str, String> {
    headers
        .iter()
        .filter(|(name, _)| *name != header::COOKIE)
        .map(|(name, value)| {
            let text = if SECRET_HEADERS.contains(&name.as_str()) {
                "[redacted]"
            } else {
                value.to_str().unwrap_or_default()
            };
            (name.as_str(), text.to_owned())
        })
        .collect()
}

/// The JSON body of a request for a report, without secrets
fn redacted_body(body: &str) -> String {
    SECRET_FIELDS_REGEX
        .replace_all(body, r#""$1":"[redacted]""#)
        .into_owned()
}

/// Whether a request is repeated after an attempt that got an answer and failed with
/// `error`. An HTTP error means here that the answer did not arrive completely.
fn is_recoverable(error: &Error) -> bool {
    error.should_retry() || matches!(error, Error::Http(_))
}

impl RustyPipeQuery {
    /// What the mapper has to know about a request; must agree with the context
    /// that [`RustyPipeQuery::get_context`] makes for it
    pub(super) fn map_context<'a>(
        &self,
        ctype: ClientType,
        id: &'a str,
        options: &MapRespOptions<'a>,
        visitor_data: &'a str,
    ) -> Result<MapRespCtx<'a>, Error> {
        Ok(MapRespCtx {
            id,
            lang: if options.unlocalized {
                Language::En
            } else {
                self.opts.lang
            },
            utc_offset: UtcOffset::from_whole_seconds(
                i32::from(self.utc_offset_minutes(ctype)) * 60,
            )
            .map_err(|_| Error::Other("utc_offset overflow".into()))?,
            deobf: options.deobf,
            visitor_data: Some(visitor_data),
            client_type: ctype,
            artist: options.artist.clone(),
            authenticated: self.opts.auth.unwrap_or_default(),
            session_po_token: options.session_po_token.clone(),
        })
    }

    /// Execute a request to the YouTube API, then deobfuscate and map the response.
    ///
    /// Runs a single attempt, returns Ok with a erroneous RequestResult in case of a
    /// HTTP or mapping error so it can be retried/reported.
    async fn execute_request_attempt<
        R: DeserializeOwned + MapResponse<M> + Debug,
        M,
        B: Serialize + ?Sized,
    >(
        &self,
        ctype: ClientType,
        id: &str,
        endpoint: &str,
        body: &B,
        ctx_src: &MapRespOptions<'_>,
    ) -> Result<RequestResult<M>, Error> {
        let visitor_data = match ctx_src
            .visitor_data
            .or(self.opts.visitor_data.as_deref())
            .map(Cow::Borrowed)
        {
            Some(vd) => vd,
            None => self.visitor_data_for(ctype).await?.into(),
        };

        let context = self
            .get_context(ctype, !ctx_src.unlocalized, &visitor_data, ctx_src.page)
            .await;
        let req_body = QBody { context, body };

        let ctx = self.map_context(ctype, id, ctx_src, &visitor_data)?;

        let request = self
            .request_builder(ctype, endpoint, ctx.visitor_data)
            .await?;
        let request = request_body::add_json_body(request, ctype, &req_body)?.build()?;

        let response = self.client.http_request_after_timeouts(&request).await?;

        let status = response.status();
        let (body, read_error) = match util::read_text(response).await {
            Ok(body) => (body, None),
            // The body did not arrive completely; a status that is an error says enough
            Err(e @ Error::Http(_)) => (String::new(), Some(e)),
            Err(e) => return Err(e),
        };
        tracing::debug!("fetched {} bytes from YT", body.len());
        if ctype == ClientType::Desktop && status.is_success() {
            self.store_consistency_token(&body);
        }

        // Redirects are not followed, so they are errors, too
        let res = if !status.is_success() {
            let error_msg = serde_json::from_str::<response::ErrorResponse>(&body)
                .map(|r| Cow::from(r.error.message));

            Err(match status {
                StatusCode::NOT_FOUND => Error::Extraction(ExtractionError::NotFound {
                    id: ctx.id.to_owned(),
                    msg: error_msg.unwrap_or("404".into()),
                }),
                StatusCode::BAD_REQUEST => {
                    Error::Extraction(ExtractionError::BadRequest(error_msg.unwrap_or_default()))
                }
                StatusCode::UNAUTHORIZED => Error::Auth(AuthError::NoLogin),
                _ => Error::HttpStatus(status.as_u16(), error_msg.unwrap_or_default()),
            })
        } else if let Some(e) = read_error {
            Err(e)
        } else {
            match serde_json::from_str::<R>(&body) {
                Ok(deserialized) => match deserialized.map_response(&ctx) {
                    Ok(mapres) => Ok(mapres),
                    Err(e) => Err(e.into()),
                },
                Err(e) => Err(Error::from(ExtractionError::from(e))),
            }
        };

        tracing::trace!("mapped response");
        Ok(RequestResult {
            res,
            status,
            body,
            request,
            visitor_data: visitor_data.into_owned(),
        })
    }

    /// Execute a request to the YouTube API, then deobfuscate and map the response.
    ///
    /// Runs up to n_request_attempts, returns Ok with a erroneous RequestResult in case of a
    /// HTTP or mapping error so it can be reported.
    async fn execute_request_inner<
        R: DeserializeOwned + MapResponse<M> + Debug,
        M,
        B: Serialize + ?Sized,
    >(
        &self,
        ctype: ClientType,
        id: &str,
        endpoint: &str,
        body: &B,
        ctx_src: &MapRespOptions<'_>,
    ) -> Result<RequestResult<M>, Error> {
        let mut last_resp = None;
        for n in 0..=self.client.inner.n_http_retries {
            let resp = self
                .execute_request_attempt::<R, M, B>(ctype, id, endpoint, body, ctx_src)
                .await?;

            let err = match &resp.res {
                Ok(_) => return Ok(resp),
                Err(e) => {
                    if !is_recoverable(e) {
                        return Ok(resp);
                    }
                    e
                }
            };

            // Remove the used visitor data from cache if the request resulted in a recoverable error
            // A login keeps its ID, as a browser does. A lost connection says nothing about the ID.
            if !matches!(err, Error::Http(_)) && self.login_key(ctype).is_none() {
                self.remove_visitor_data(&resp.visitor_data);
            }

            if n != self.client.inner.n_http_retries {
                retry_pause(n, &err.to_string()).await;
            }

            last_resp = Some(resp);
        }
        Ok(last_resp.expect("the loop runs at least once"))
    }

    /// Execute a request to the YouTube API, then deobfuscate and map the response.
    ///
    /// Creates a report in case of failure for easy debugging.
    ///
    /// # Parameters
    /// - `ctype`: Client type (`Desktop`, `DesktopMusic`, `Android`, ...)
    /// - `operation`: Name of the RustyPipe operation (only for reporting, e.g. `get_player`)
    /// - `id`: ID of the requested entity (Video ID, Channel ID, ...).
    ///   The ID is included in reports and is also passed to the mapper for validating the response.
    ///   Set it to an empty string if you are not requesting an entity with an ID.
    /// - `endpoint`: YouTube API endpoint (`https://www.youtube.com/youtubei/v1/<XYZ>?key=...`)
    /// - `body`: Serializable request body to be sent in json format
    /// - `ctx_src`: Context source (additional parameters for fetching and mapping, used to build the MapRespCtx)
    pub(super) async fn execute_request_ctx<
        R: DeserializeOwned + MapResponse<M> + Debug,
        M,
        B: Serialize + ?Sized,
    >(
        &self,
        ctype: ClientType,
        operation: &str,
        id: &str,
        endpoint: &str,
        body: &B,
        ctx_src: MapRespOptions<'_>,
    ) -> Result<M, Error> {
        tracing::debug!("getting {}({})", operation, id);

        let req_res = self
            .with_fixed_login(ctype)
            .execute_request_inner::<R, M, B>(ctype, id, endpoint, body, &ctx_src)
            .await?;
        let request = req_res.request;

        let (level, error, msgs, res) = match req_res.res {
            Ok(mapres) => {
                let level = if mapres.warnings.is_empty() {
                    Level::DBG
                } else {
                    Level::WRN
                };
                (level, None, mapres.warnings, Ok(mapres.c))
            }
            Err(e) => {
                let level = if e.should_report() {
                    Level::ERR
                } else {
                    Level::DBG
                };
                (level, Some(e.to_string()), Vec::new(), Err(e))
            }
        };

        if level > Level::DBG || self.opts.report {
            if let Some(reporter) = &self.client.inner.reporter {
                let report = Report {
                    info: self.rp_info(),
                    level,
                    operation: &format!("{operation}({id})"),
                    error,
                    msgs,
                    deobf_data: ctx_src.deobf.cloned(),
                    http_request: HTTPRequest {
                        url: request.url().as_str(),
                        method: request.method().as_str(),
                        req_header: Some(redacted_headers(request.headers())),
                        req_body: request_body::body_text(&request).map(|b| redacted_body(&b)),
                        status: req_res.status.into(),
                        resp_body: req_res.body,
                    },
                };
                reporter.report(&report);
            }
        }

        if res.is_ok() && level > Level::DBG && self.opts.strict {
            return Err(Error::Extraction(ExtractionError::DeserializationWarnings));
        }

        res
    }

    /// Execute a request to the YouTube API, then map the response.
    ///
    /// Creates a report in case of failure for easy debugging.
    ///
    /// # Parameters
    /// - `ctype`: Client type (`Desktop`, `DesktopMusic`, `Android`, ...)
    /// - `operation`: Name of the RustyPipe operation (only for reporting, e.g. `get_player`)
    /// - `id`: ID of the requested entity (Video ID, Channel ID, ...).
    ///   The ID is included in reports and is also passed to the mapper for validating the response.
    ///   Set it to an empty string if you are not requesting an entity with an ID.
    /// - `endpoint`: YouTube API endpoint (`https://www.youtube.com/youtubei/v1/<XYZ>?key=...`)
    /// - `body`: Serializable request body to be sent in json format
    pub(super) async fn execute_request<
        R: DeserializeOwned + MapResponse<M> + Debug,
        M,
        B: Serialize + ?Sized,
    >(
        &self,
        ctype: ClientType,
        operation: &str,
        id: &str,
        endpoint: &str,
        body: &B,
    ) -> Result<M, Error> {
        self.execute_request_ctx::<R, M, B>(
            ctype,
            operation,
            id,
            endpoint,
            body,
            MapRespOptions::default(),
        )
        .await
    }

    /// Execute a request to the YouTube API and return the response string
    ///
    /// # Parameters
    /// - `ctype`: Client type (`Desktop`, `DesktopMusic`, `Android`, ...)
    /// - `endpoint`: YouTube API endpoint (`https://www.youtube.com/youtubei/v1/<XYZ>?key=...`)
    /// - `body`: Serializable request body to be sent in json format
    pub async fn raw<B: Serialize + ?Sized>(
        &self,
        ctype: ClientType,
        endpoint: &str,
        body: &B,
    ) -> Result<String, Error> {
        let query = self.with_fixed_login(ctype);
        let visitor_data = match query.opts.visitor_data.as_deref().map(Cow::Borrowed) {
            Some(vd) => vd,
            None => query.visitor_data_for(ctype).await?.into(),
        };

        let context = query
            .get_context(ctype, true, &visitor_data, WebPage::default())
            .await;
        let req_body = QBody { context, body };

        let request = query
            .request_builder(ctype, endpoint, Some(&visitor_data))
            .await?;
        let request = request_body::add_json_body(request, ctype, &req_body)?.build()?;

        self.client.http_request_txt(&request).await
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    #[test]
    fn reports_name_no_login_and_no_visitor() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("secret"));
        for name in SECRET_HEADERS {
            headers.insert(name, HeaderValue::from_static("secret"));
        }
        headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        let headers = redacted_headers(&headers);
        assert_eq!(headers.get("cookie"), None);
        assert_eq!(headers["accept"], "*/*");
        for name in SECRET_HEADERS {
            assert_eq!(headers[name], "[redacted]", "{name}");
        }

        let body = r#"{"visitorData":"secret","a":[{"encryptedTokenJarContents":"se\"cret"}],"b":"c","poToken":"secret"}"#;
        assert_eq!(
            redacted_body(body),
            r#"{"visitorData":"[redacted]","a":[{"encryptedTokenJarContents":"[redacted]"}],"b":"c","poToken":"[redacted]"}"#
        );
    }

    #[test]
    fn incomplete_answers_are_fetched_again() {
        assert!(is_recoverable(&Error::Http("timeout".into())), "timeout");
        assert!(is_recoverable(&Error::HttpStatus(500, "".into())), "500");
        assert!(!is_recoverable(&Error::HttpStatus(403, "".into())), "403");
    }

    /// The body of `RustyPipeQuery::drm_license`
    #[test]
    fn reports_do_not_hold_the_drm_session() {
        let body = r#"{"videoId":"id","sessionId":"secret","licenseRequest":"c2VjcmV0","drmParams":"secret"}"#;
        assert_eq!(
            redacted_body(body),
            r#"{"videoId":"id","sessionId":"[redacted]","licenseRequest":"[redacted]","drmParams":"[redacted]"}"#
        );
    }
}
