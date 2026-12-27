//! Proof-of-origin tokens, made by the external `rustypipe-botguard` program

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};
use std::{fmt, io, thread};

use time::OffsetDateTime;
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::error::{Error, ExtractionError};

use super::RustyPipeQuery;

const BOTGUARD_API_VERSION: &str = "1";

/// Longest run of the program for one set of tokens, which includes its own
/// requests to YouTube when it has no valid snapshot
const BOTGUARD_TIMEOUT: Duration = Duration::from_secs(60);

/// Longest run of the program to state its version
const BOTGUARD_VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Most programs that run at the same time. Each one is a JavaScript engine, and
/// every player request starts one unless the tokens are cached.
const MAX_BOTGUARD_PROCESSES: usize = 8;

pub(super) struct BotguardCfg {
    pub(super) program: OsString,
    pub(super) version: String,
    pub(super) snapshot_file: PathBuf,
    pub(super) po_token_cache: bool,
    /// One permit for each program that may run
    pub(super) slots: Semaphore,
}

impl BotguardCfg {
    pub(super) fn new_slots() -> Semaphore {
        Semaphore::new(MAX_BOTGUARD_PROCESSES)
    }
}

/// Proof-of-origin token
#[derive(Clone, PartialEq, Eq)]
pub struct PoToken {
    /// PO token value
    pub po_token: String,
    /// Date until which the token is valid
    pub valid_until: OffsetDateTime,
}

/// Without the token itself
impl fmt::Debug for PoToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PoToken")
            .field("valid_until", &self.valid_until)
            .finish_non_exhaustive()
    }
}

/// Like [`output_within`], for callers that are not async
fn blocking_output_within(
    command: &mut std::process::Command,
    timeout: Duration,
) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    while child.try_wait()?.is_none() {
        if started.elapsed() > timeout {
            child.kill()?;
            child.wait()?;
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    child.wait_with_output()
}

/// Check if a valid Botguard binary is available at the given location
pub(super) fn detect_botguard_bin(program: OsString) -> Result<(OsString, String), Error> {
    let out = blocking_output_within(
        std::process::Command::new(&program).arg("--version"),
        BOTGUARD_VERSION_TIMEOUT,
    )
    .map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::Other("rustypipe-botguard binary not found".into())
        } else {
            Error::Other(format!("error calling rustypipe-botguard {e}").into())
        }
    })?;
    if !out.status.success() {
        return Err(Error::Extraction(ExtractionError::Botguard(
            format!("version check failed with status {}", out.status).into(),
        )));
    }
    let output = String::from_utf8_lossy(&out.stdout);
    let pat = "rustypipe-botguard-api ";
    let (before, after) = output.split_once(pat).ok_or(Error::Other(
        "no rustypipe-botguard-api version returned".into(),
    ))?;
    let api_version = after
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    if api_version != BOTGUARD_API_VERSION {
        return Err(Error::Other(
            format!(
                "incompatible rustypipe-botguard-api version {api_version}, expected {BOTGUARD_API_VERSION}"
            )
            .into(),
        ));
    }
    let version = before.lines().next().unwrap_or_default().to_owned();
    Ok((program, version))
}

/// Run `command` and return its output. It is killed if it takes longer than
/// `timeout` or if the caller stops waiting.
async fn output_within(mut command: Command, timeout: Duration) -> Result<Output, Error> {
    tokio::time::timeout(timeout, command.kill_on_drop(true).output())
        .await
        .map_err(|_| Error::Extraction(ExtractionError::Botguard("timed out".into())))?
        .map_err(|e| Error::Extraction(ExtractionError::Botguard(e.to_string().into())))
}

/// Like [`output_within`], once one of the `slots` is free. Waiting for it is given
/// up after `timeout`, too.
async fn output_in_slot(
    slots: &Semaphore,
    command: Command,
    timeout: Duration,
) -> Result<Output, Error> {
    let _slot = tokio::time::timeout(timeout, slots.acquire())
        .await
        .map_err(|_| Error::Extraction(ExtractionError::Botguard("too many running".into())))?
        .map_err(|e| Error::Extraction(ExtractionError::Botguard(e.to_string().into())))?;
    output_within(command, timeout).await
}

impl RustyPipeQuery {
    /// Generate PO tokens
    pub(super) async fn get_po_tokens(
        &self,
        idents: &[&str],
    ) -> Result<(Vec<String>, OffsetDateTime), Error> {
        let bg = self
            .client
            .inner
            .botguard
            .as_ref()
            .ok_or(ExtractionError::Botguard("not enabled".into()))?;

        let start = Instant::now();
        let mut command = Command::new(&bg.program);
        command
            .arg("--snapshot-file")
            .arg(&bg.snapshot_file)
            .arg("--")
            .args(idents);
        let cmd = output_in_slot(&bg.slots, command, BOTGUARD_TIMEOUT).await?;
        if !cmd.status.success() {
            return Err(Error::Extraction(ExtractionError::Botguard(
                String::from_utf8_lossy(&cmd.stderr).into_owned().into(),
            )));
        }

        let output = String::from_utf8(cmd.stdout)
            .map_err(|e| Error::Extraction(ExtractionError::Botguard(e.to_string().into())))?;

        let mut words = output.split_whitespace();
        let mut tokens = Vec::with_capacity(idents.len());
        for _ in 0..idents.len() {
            tokens.push(
                words
                    .next()
                    .ok_or(ExtractionError::Botguard("too few tokens returned".into()))?
                    .to_owned(),
            );
        }

        let mut valid_until = None;
        let mut from_snapshot = false;
        for word in words {
            if let Some((k, v)) = word.split_once('=') {
                match k {
                    "valid_until" => {
                        valid_until = Some(
                            v.parse::<i64>()
                                .ok()
                                .and_then(|x| OffsetDateTime::from_unix_timestamp(x).ok())
                                .ok_or(ExtractionError::Botguard(
                                    format!("invalid validity date: {v}").into(),
                                ))?,
                        );
                    }
                    "from_snapshot" => {
                        from_snapshot = v.eq_ignore_ascii_case("true") || v == "1";
                    }
                    _ => {}
                }
            }
        }

        let valid_until =
            valid_until.unwrap_or_else(|| OffsetDateTime::now_utc() + time::Duration::hours(12));

        tracing::debug!(
            "generated PO token (valid_until {}, from_snapshot={}, took {}ms)",
            valid_until,
            from_snapshot,
            start.elapsed().as_millis()
        );
        Ok((tokens, valid_until))
    }

    /// Get a session-bound PO token (either from cache or newly generated)
    pub(super) async fn get_session_po_token(&self, visitor_data: &str) -> Result<PoToken, Error> {
        if let Some(po_token) = self.client.inner.visitor_data_cache.get_pot(visitor_data) {
            return Ok(po_token);
        }

        let po_token = self.get_po_token(visitor_data).await?;
        self.client
            .inner
            .visitor_data_cache
            .store_pot(visitor_data, po_token.clone());
        Ok(po_token)
    }

    /// Get a PO token (Proof-of-origin token)
    ///
    /// PO tokens are used by the web-based YouTube clients for requesting player data and video streams.
    ///
    /// See <https://codeberg.org/ThetaDev/rustypipe-botguard> for more information
    pub async fn get_po_token<S: AsRef<str>>(&self, ident: S) -> Result<PoToken, Error> {
        let (tokens, valid_until) = self.get_po_tokens(&[ident.as_ref()]).await?;

        Ok(PoToken {
            po_token: tokens
                .into_iter()
                .next()
                .ok_or(ExtractionError::Botguard("too few tokens returned".into()))?,
            valid_until,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_hangs_is_given_up_without_async() {
        let mut command = std::process::Command::new("sleep");
        let start = Instant::now();
        let err = blocking_output_within(command.arg("10"), Duration::from_millis(50)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5), "waited too long");
    }

    #[tokio::test]
    async fn a_program_that_hangs_is_given_up() {
        let mut command = Command::new("sleep");
        command.arg("10");
        let start = Instant::now();
        let err = output_within(command, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "extraction error: botguard error: timed out"
        );
        assert!(start.elapsed() < Duration::from_secs(5), "waited too long");
    }

    #[tokio::test]
    async fn only_so_many_programs_run_at_once() {
        let slots = Semaphore::new(1);
        let timeout = Duration::from_millis(50);
        let running = slots.acquire().await.unwrap();
        let err = output_in_slot(&slots, Command::new("true"), timeout)
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "extraction error: botguard error: too many running"
        );

        drop(running);
        let output = output_in_slot(&slots, Command::new("true"), Duration::from_secs(5))
            .await
            .unwrap();
        assert!(output.status.success(), "{:?}", output.status);
        assert_eq!(slots.available_permits(), 1, "the slot is free again");
    }
}
