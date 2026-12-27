//! Consistency tokens: what YouTube asks a signed-in page to send back.
//!
//! Some answers carry `responseContext.consistencyTokenJar`, a token that lets
//! YouTube's servers see the viewer's own recent changes. The page repeats the
//! newest one unchanged in `context.request.consistencyTokenJars` of every later
//! request until it expires (600 s in the captures of 2026-12-24 and 2026-12-27),
//! then sends an empty list.
//!
//! Tokens belong to one login: they are kept per datasync ID, in memory only.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::RustyPipeQuery;

/// A token is dropped after this time, whatever lifetime the answer states
const MAX_LIFETIME: Duration = Duration::from_secs(3600);

/// A consistency token as answers carry it and requests repeat it
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConsistencyTokenJar {
    encrypted_token_jar_contents: String,
    expiration_seconds: String,
}

impl fmt::Debug for ConsistencyTokenJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConsistencyTokenJar")
            .field("expiration_seconds", &self.expiration_seconds)
            .finish_non_exhaustive()
    }
}

impl ConsistencyTokenJar {
    /// The newest token in an answer's JSON text.
    ///
    /// `get_watch` answers with a list of parts, the other endpoints with one
    /// object.
    pub(super) fn from_answer(answer: &str) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Answer {
            Parts(Vec<Part>),
            Single(Part),
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Part {
            response_context: Option<ResponseContext>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ResponseContext {
            consistency_token_jar: Option<ConsistencyTokenJar>,
        }

        // Few answers carry a token: skip the second pass over the others
        if !answer.contains("\"consistencyTokenJar\"") {
            return None;
        }
        let parts = match serde_json::from_str::<Answer>(answer).ok()? {
            Answer::Parts(parts) => parts,
            Answer::Single(part) => vec![part],
        };
        parts
            .into_iter()
            .rev()
            .find_map(|part| part.response_context?.consistency_token_jar)
    }

    fn lifetime(&self) -> Option<Duration> {
        let seconds = self.expiration_seconds.parse::<u64>().ok()?;
        Some(Duration::from_secs(seconds).min(MAX_LIFETIME))
    }
}

/// The unexpired token of each login
#[derive(Default)]
pub(super) struct ConsistencyTokens {
    by_login: Mutex<HashMap<String, (ConsistencyTokenJar, Instant)>>,
}

impl ConsistencyTokens {
    /// Keep the token `jar` that an answer to `login` carried at `now`
    pub(super) fn store(&self, login: &str, jar: ConsistencyTokenJar, now: Instant) {
        let Some(expires) = jar.lifetime().and_then(|t| now.checked_add(t)) else {
            return;
        };
        if let Ok(mut by_login) = self.by_login.lock() {
            by_login.retain(|_, (_, expires)| *expires > now);
            by_login.insert(login.to_owned(), (jar, expires));
        }
    }

    /// The tokens a request of `login` sends at `now`: the newest one, or none
    pub(super) fn get(&self, login: &str, now: Instant) -> Vec<ConsistencyTokenJar> {
        let Ok(by_login) = self.by_login.lock() else {
            return Vec::new();
        };
        by_login
            .get(login)
            .filter(|(_, expires)| *expires > now)
            .map(|(jar, _)| jar.clone())
            .into_iter()
            .collect()
    }
}

impl RustyPipeQuery {
    /// The login whose consistency tokens this query sends and keeps; none
    /// without a login or before its IDs are known
    fn consistency_login(&self) -> Option<String> {
        if self.opts.auth != Some(true) {
            return None;
        }
        self.web_auth_cookie().ok()?.datasync_id()
    }

    /// `context.request.consistencyTokenJars` of a desktop request
    pub(super) fn consistency_token_jars(&self) -> Vec<ConsistencyTokenJar> {
        self.consistency_login()
            .map(|login| {
                let tokens = &self.client.inner.consistency_tokens;
                tokens.get(&login, Instant::now())
            })
            .unwrap_or_default()
    }

    /// Keep the consistency token of a desktop answer for this query's login
    pub(super) fn store_consistency_token(&self, answer: &str) {
        let Some(login) = self.consistency_login() else {
            return;
        };
        if let Some(jar) = ConsistencyTokenJar::from_answer(answer) {
            let tokens = &self.client.inner.consistency_tokens;
            tokens.store(&login, jar, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(contents: &str) -> ConsistencyTokenJar {
        ConsistencyTokenJar {
            encrypted_token_jar_contents: contents.to_owned(),
            expiration_seconds: "600".to_owned(),
        }
    }

    #[test]
    fn the_token_is_read_from_both_answer_shapes() {
        let with_token = r#"{"responseContext": {"consistencyTokenJar":
            {"encryptedTokenJarContents": "t1", "expirationSeconds": "600"}}}"#;
        let without = r#"{"responseContext": {}, "contents": {}}"#;
        assert_eq!(
            ConsistencyTokenJar::from_answer(with_token),
            Some(jar("t1"))
        );
        assert_eq!(ConsistencyTokenJar::from_answer(without), None);
        let parts = format!("[{with_token}, {without}]");
        assert_eq!(ConsistencyTokenJar::from_answer(&parts), Some(jar("t1")));
    }

    #[test]
    fn a_token_stays_with_its_login_and_expires() {
        let tokens = ConsistencyTokens::default();
        let start = Instant::now();
        tokens.store("alice||", jar("t1"), start);
        tokens.store("alice||", jar("t2"), start);
        let later = start + Duration::from_secs(599);
        assert_eq!(tokens.get("alice||", later), [jar("t2")]);
        assert_eq!(tokens.get("bob||", later), []);
        assert_eq!(tokens.get("alice||", start + Duration::from_secs(600)), []);
    }

    #[test]
    fn a_token_is_not_shown_in_debug_output() {
        assert!(!format!("{:?}", jar("secret")).contains("secret"));
    }
}
