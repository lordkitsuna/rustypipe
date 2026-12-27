//! Client-wide OAuth login of the TV client

use std::fmt;
use std::time::{Duration, Instant};

use reqwest::{header, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::error::{AuthError, Error};
use crate::util;

use super::client_type::TV_UA;
use super::endpoints::{YOUTUBE_HOME_URL, YOUTUBE_TV_URL};
use super::RustyPipe;

const OAUTH_CLIENT_ID: &str =
    "861556708454-d6dlm3lh05idd8npek18k6be8ba3oc68.apps.googleusercontent.com";
const OAUTH_CLIENT_SECRET: &str = "SboVhoG9s0rNafixCSGGKXAT";
const OAUTH_SCOPES: &str = "http://gdata.youtube.com https://www.googleapis.com/auth/youtube";

#[derive(Debug, Serialize)]
struct OauthCodeRequest {
    client_id: &'static str,
    device_id: String,
    device_model: &'static str,
    scope: &'static str,
}

/// Device code used for logging a user into YouTube
///
/// The login process works as follows:
/// 1. Obtain a user code and show it to the user
/// 2. The user opens the login page under <https://google.com/device>, enters the code and logs in with his account
/// 3. The application has to check periodically if the login has succeeded using [`RustyPipe::user_auth_login`] or [`RustyPipe::user_auth_wait_for_login`]
/// 4. If the login is successful, the application receives a valid access/refresh token pair which can be used to access YouTube
#[derive(Deserialize)]
pub struct OauthDeviceCode {
    device_code: String,
    /// Code to be shown to the user to log himself in
    pub user_code: String,
    /// Time in seconds until the code expires
    pub expires_in: u32,
    /// Interval in seconds for checking if the login was completed
    pub interval: u32,
    /// URL to the login page (<https://google.com/device>)
    pub verification_url: String,
}

/// Without the device code: who has it receives the login
impl fmt::Debug for OauthDeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OauthDeviceCode")
            .field("user_code", &self.user_code)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .field("verification_url", &self.verification_url)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize)]
struct OauthTokenRequest<'a> {
    client_id: &'static str,
    client_secret: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<&'a str>,
    grant_type: &'static str,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OauthTokenResponse {
    Ok(OauthTokenResponseInner),
    Error {
        error: String,
        #[serde(default)]
        error_description: String,
    },
}

#[derive(Deserialize)]
struct OauthTokenResponseInner {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct OauthToken {
    pub(super) access_token: String,
    pub(super) refresh_token: String,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) expires_at: OffsetDateTime,
}

/// Without the tokens
impl fmt::Debug for OauthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OauthToken")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl OauthToken {
    fn from_response(
        value: OauthTokenResponseInner,
        refresh_token: Option<String>,
    ) -> Result<Self, Error> {
        Ok(Self {
            access_token: value.access_token,
            refresh_token: value
                .refresh_token
                .or(refresh_token)
                .ok_or(Error::Other("missing refresh token".into()))?,
            expires_at: util::now_sec() + Duration::from_secs(value.expires_in.into()),
        })
    }
}

/// Read the JSON answer of the login server, with the size limit of all answers
async fn read_answer<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    let text = util::read_text(response).await?;
    // Without the parser's message, which may quote a token
    serde_json::from_str(&text)
        .map_err(|_| Error::Http("the answer of the login server could not be read".into()))
}

impl RustyPipe {
    /// Get a new device code for logging into YouTube
    pub async fn user_auth_get_code(&self) -> Result<OauthDeviceCode, Error> {
        tracing::debug!("getting OAuth user code");

        let code_request = OauthCodeRequest {
            client_id: OAUTH_CLIENT_ID,
            device_id: util::random_uuid(),
            device_model: "ytlr:samsung:smarttv",
            scope: OAUTH_SCOPES,
        };

        let response = self
            .inner
            .http
            .post("https://www.youtube.com/o/oauth2/device/code")
            .header(header::USER_AGENT, TV_UA)
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header(header::REFERER, YOUTUBE_TV_URL)
            .json(&code_request)
            .send()
            .await?
            .error_for_status()?;
        read_answer(response).await
    }

    /// Attempt to log in the user using the given device code
    ///
    /// Returns `true` if the user has successfully logged in using the code.
    ///
    /// Returns `false` if the user has not logged in yet, in this case repeat
    /// the login attempt after a few seconds.
    /// The function [`RustyPipe::user_auth_wait_for_login`] does this automatically.
    pub async fn user_auth_login(&self, code: &OauthDeviceCode) -> Result<bool, Error> {
        tracing::debug!("OAuth login attempt");

        let token_request = OauthTokenRequest {
            client_id: OAUTH_CLIENT_ID,
            client_secret: OAUTH_CLIENT_SECRET,
            code: Some(&code.device_code),
            refresh_token: None,
            grant_type: "http://oauth.net/grant_type/device/1.0",
        };

        let response = self
            .inner
            .http
            .post("https://www.youtube.com/o/oauth2/token")
            .header(header::USER_AGENT, TV_UA)
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header(header::REFERER, YOUTUBE_TV_URL)
            .json(&token_request)
            .send()
            .await?
            .error_for_status()?;

        match read_answer::<OauthTokenResponse>(response).await? {
            OauthTokenResponse::Ok(token) => {
                let token = OauthToken::from_response(token, None)?;
                self.inner.cache.set_oauth_token(token);
                self.store_cache().await;
                Ok(true)
            }
            OauthTokenResponse::Error {
                error,
                error_description,
            } => match error.as_str() {
                "authorization_pending" => Ok(false),
                "expired_token" => Err(Error::Auth(AuthError::DeviceCodeExpired)),
                _ => Err(Error::Auth(AuthError::Other(format!(
                    "{error}: {error_description}"
                )))),
            },
        }
    }

    /// Attempt to refresh the OAuth access token to check if the user is successfully logged in
    /// and the session is still valid.
    pub async fn user_auth_check_login(&self) -> Result<(), Error> {
        if let Some(token) = self.inner.cache.oauth_token() {
            let new_token = self.user_auth_refresh_token(&token.refresh_token).await?;
            self.inner
                .cache
                .replace_oauth_token(&token.refresh_token, Some(new_token));
            self.store_cache().await;
            Ok(())
        } else {
            Err(Error::Auth(AuthError::NoLogin))
        }
    }

    /// Attempt to log in the user using the given device code.
    ///
    /// This function waits until the login was successful, an error occurred or the
    /// lifetime of the code is over.
    pub async fn user_auth_wait_for_login(&self, code: &OauthDeviceCode) -> Result<(), Error> {
        let lifetime = Duration::from_secs(code.expires_in.into());
        let interval = Duration::from_secs(code.interval.max(1).into());
        let start = Instant::now();
        while !self.user_auth_login(code).await? {
            if start.elapsed() >= lifetime {
                return Err(Error::Auth(AuthError::DeviceCodeExpired));
            }
            tokio::time::sleep(interval).await;
        }
        Ok(())
    }

    /// Log out the user and remove the OAuth token from the cache
    pub async fn user_auth_logout(&self) -> Result<(), Error> {
        #[derive(Serialize)]
        struct RevokeRequest<'a> {
            token: &'a str,
        }

        let cache_token = self
            .inner
            .cache
            .oauth_token()
            .ok_or(Error::Auth(AuthError::NoLogin))?;
        let revoke_request = RevokeRequest {
            token: &cache_token.refresh_token,
        };

        let resp = self
            .inner
            .http
            .post("https://www.youtube.com/o/oauth2/revoke")
            .header(header::USER_AGENT, TV_UA)
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header(header::REFERER, YOUTUBE_TV_URL)
            .json(&revoke_request)
            .send()
            .await?;

        if let Err(estatus) = resp.error_for_status_ref().map(|_| ()) {
            if let Ok(OauthTokenResponse::Error {
                error,
                error_description,
            }) = read_answer::<OauthTokenResponse>(resp).await
            {
                // User is already logged out
                if error == "invalid_token" {
                    tracing::info!("user already logged out ({error}: {error_description})");
                } else {
                    return Err(Error::Other(format!("{error}: {error_description}").into()));
                }
            } else {
                return Err(estatus.into());
            }
        }
        self.user_auth_remove_token(&cache_token.refresh_token)
            .await;
        Ok(())
    }

    /// Remove the OAuth login with the given refresh token from the cache
    async fn user_auth_remove_token(&self, refresh_token: &str) {
        self.inner.cache.replace_oauth_token(refresh_token, None);
        self.store_cache().await;
    }

    /// Obtain a new OAuth token using the given refresh token
    async fn user_auth_refresh_token(&self, refresh_token: &str) -> Result<OauthToken, Error> {
        tracing::debug!("refreshing OAuth token");

        let token_request = OauthTokenRequest {
            client_id: OAUTH_CLIENT_ID,
            client_secret: OAUTH_CLIENT_SECRET,
            code: None,
            refresh_token: Some(refresh_token),
            grant_type: "refresh_token",
        };

        let response = self
            .inner
            .http
            .post("https://www.youtube.com/o/oauth2/token")
            .header(header::USER_AGENT, TV_UA)
            .header(header::ORIGIN, YOUTUBE_HOME_URL)
            .header(header::REFERER, YOUTUBE_TV_URL)
            .json(&token_request)
            .send()
            .await?;

        match read_answer::<OauthTokenResponse>(response).await? {
            OauthTokenResponse::Ok(token) => {
                OauthToken::from_response(token, Some(refresh_token.to_owned()))
            }
            OauthTokenResponse::Error {
                error,
                error_description,
            } => {
                // If the token is expired or revoked, remove it from the client
                if error == "invalid_grant" {
                    self.user_auth_remove_token(refresh_token).await;
                }
                Err(Error::Auth(AuthError::Refresh(format!(
                    "{error}: {error_description}"
                ))))
            }
        }
    }

    /// Get the OAuth access token for accessing YouTube as an authenticated user
    pub async fn user_auth_access_token(&self) -> Result<String, Error> {
        if let Some(token) = self.inner.cache.oauth_token() {
            if token.expires_at < (OffsetDateTime::now_utc() + Duration::from_secs(60)) {
                let new_token = self.user_auth_refresh_token(&token.refresh_token).await?;
                let access_token = new_token.access_token.clone();

                self.inner
                    .cache
                    .replace_oauth_token(&token.refresh_token, Some(new_token));
                self.store_cache().await;

                Ok(access_token)
            } else {
                Ok(token.access_token)
            }
        } else {
            Err(Error::Auth(AuthError::NoLogin))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use reqwest::Client;
    use tokio::task;

    use super::*;

    /// The answer of a local server: `json`, then as many MiB of spaces
    async fn answer(json: &'static str, padding_mib: usize) -> Result<OauthTokenResponse, Error> {
        const MIB: usize = 1024 * 1024;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let read = stream.read(&mut [0; 4096]).unwrap();
            assert_ne!(read, 0, "a request was sent");
            let length = json.len() + padding_mib * MIB;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{json}");
            stream.write_all(head.as_bytes()).unwrap();
            let spaces = vec![b' '; MIB];
            for _ in 0..padding_mib {
                // The client hangs up once it has read too much
                if stream.write_all(&spaces).is_err() {
                    break;
                }
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let answer = read_answer(client.get(url).send().await.unwrap()).await;
        // Awaited, not joined: the client's side is closed by this thread
        server.await.unwrap();
        answer
    }

    #[tokio::test]
    async fn answers_of_the_login_server_are_limited_in_size() {
        let json = r#"{"error":"authorization_pending"}"#;
        let small = answer(json, 1).await;
        assert!(
            matches!(small, Ok(OauthTokenResponse::Error { .. })),
            "a normal answer is read"
        );
        assert!(answer(json, 65).await.is_err(), "a huge answer is refused");
    }
}
