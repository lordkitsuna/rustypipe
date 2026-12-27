//! Runs the solver of YouTube's player JavaScript, which transforms the
//! signature and `n` parameters of stream URLs, in a QuickJS engine.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::Client;
use rquickjs::context::EvalOptions;
use rquickjs::{Context, Ctx, Function, Object, Runtime};
use serde::{Deserialize, Serialize};
use tokio::task;

use crate::error::internal::DeobfError;
use crate::error::Error;
use crate::report::{HTTPRequest, Level, Report, Reporter, RustyPipeInfo};
use crate::util;

/// The evaluated solver of one player version
pub struct Deobfuscator {
    ctx: Context,
    timer: Arc<RunTimer>,
    /// Longest run of one signature or `n` transform
    call_limit: Duration,
}

/// The solver every player request uses
static SHARED: SolverSlot = SolverSlot::new();

/// Keeps the evaluated solver of the current player. Evaluating the 4+ MB
/// preprocessed player costs 0.3-0.8 s of CPU, so it is done once per player
/// version instead of once per request.
struct SolverSlot(Mutex<Option<(DeobfKey, Arc<Deobfuscator>)>>);

impl SolverSlot {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// The solver for `key`, without waiting: [`None`] if it is not there or
    /// is being built
    fn get(&self, key: &DeobfKey) -> Option<Arc<Deobfuscator>> {
        let slot = self.0.try_lock().ok()?;
        let (cached, deobf) = slot.as_ref()?;
        if cached == key {
            Some(Arc::clone(deobf))
        } else {
            None
        }
    }

    /// The solver for `data`: reused while the player is the same, rebuilt
    /// (and the old one dropped) when it changes
    fn get_or_build(&self, data: &DeobfData) -> Result<Arc<Deobfuscator>, DeobfError> {
        // Locked while building: requests that start together wait for one
        // solver instead of building one each.
        let Ok(mut slot) = self.0.lock() else {
            // A build panicked. Work without the slot from then on.
            return Ok(Arc::new(Deobfuscator::new(data)?));
        };
        let key = DeobfKey::of(data);
        if let Some((cached, deobf)) = slot.as_ref() {
            if *cached == key {
                return Ok(Arc::clone(deobf));
            }
        }
        let deobf = Arc::new(Deobfuscator::new(data)?);
        *slot = Some((key, Arc::clone(&deobf)));
        Ok(deobf)
    }
}

/// What identifies the solver code of one [`DeobfData`].
#[derive(PartialEq, Eq)]
struct DeobfKey {
    js_url: String,
    sts: String,
    sig_len: usize,
    nsig_len: usize,
    code_hash: u64,
}

impl DeobfKey {
    fn of(data: &DeobfData) -> Self {
        let mut hasher = DefaultHasher::new();
        data.sig_fn.hash(&mut hasher);
        data.nsig_fn.hash(&mut hasher);
        Self {
            js_url: data.js_url.clone(),
            sts: data.sts.clone(),
            sig_len: data.sig_fn.len(),
            nsig_len: data.nsig_fn.len(),
            code_hash: hasher.finish(),
        }
    }
}

/// The solver code of one player version, as it is stored in the cache
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeobfData {
    /// URL of the player JavaScript
    pub js_url: String,
    /// Code defining `deobf_sig` (and `deobf_nsig`, see [`DeobfData::extract_fns`])
    pub sig_fn: String,
    /// Code defining `deobf_nsig` if `sig_fn` does not
    pub nsig_fn: String,
    /// Signature timestamp, sent to YouTube with player requests
    pub sts: String,
}

impl DeobfData {
    /// Download and extract the latest deobfuscation data from YouTube
    ///
    /// Creates a report if the data could not be extracted
    pub async fn extract(http: &Client, reporter: Option<&dyn Reporter>) -> Result<Self, Error> {
        let js_url = get_player_js_url(http).await?;
        let player_js = get_response(http, &js_url).await?;
        tracing::debug!("downloaded player.js from {}", js_url);

        // The solver needs a few CPU seconds per player version: keep it off
        // the async worker threads.
        let (res, player_js) = {
            let js_url = js_url.clone();
            task::spawn_blocking(move || {
                let res = Self::extract_fns(&js_url, &player_js);
                (res, player_js)
            })
            .await
            .map_err(|e| DeobfError::Other(format!("deobfuscation task failed: {e}").into()))?
        };

        if let Err(e) = &res {
            if let Some(reporter) = reporter {
                let report = Report {
                    info: RustyPipeInfo::new(None, None),
                    level: Level::ERR,
                    operation: "extract_deobf",
                    error: Some(e.to_string()),
                    msgs: vec![],
                    deobf_data: None,
                    http_request: HTTPRequest {
                        url: &js_url,
                        method: "GET",
                        req_header: None,
                        req_body: None,
                        status: 200,
                        resp_body: player_js,
                    },
                };
                reporter.report(&report);
            }
        }
        res
    }

    /// Extract the deobfuscation code from the player JS with the vendored
    /// yt-dlp-ejs solver. `sig_fn` holds the solver's
    /// preprocessed player, which defines both `deobf_sig` and `deobf_nsig`;
    /// `nsig_fn` stays empty. The result is checked once before it is cached.
    pub fn extract_fns(js_url: &str, player_js: &str) -> Result<Self, Error> {
        let sts = get_sts(player_js)?;
        let js_url = js_url.to_owned();
        let player_js = player_js.to_owned();
        Ok(on_solver_thread(EXTRACT_TIME_LIMIT, move || {
            let preprocessed = ejs_preprocess(&player_js)?;
            let data = Self {
                js_url,
                sig_fn: ejs_wrapper(&preprocessed),
                nsig_fn: String::new(),
                sts,
            };
            verify(&data)?;
            Ok(data)
        })?)
    }
}

impl Deobfuscator {
    /// The shared solver for `data`. This evaluates the whole player if it is
    /// not ready: async code calls [`prepare_shared`](Self::prepare_shared) first.
    pub fn shared(data: &DeobfData) -> Result<Arc<Self>, DeobfError> {
        SHARED.get_or_build(data)
    }

    /// Make the shared solver for `data` ready on a blocking thread
    pub async fn prepare_shared(data: &DeobfData) -> Result<(), DeobfError> {
        if SHARED.get(&DeobfKey::of(data)).is_some() {
            return Ok(());
        }
        let data = data.clone();
        task::spawn_blocking(move || Self::shared(&data).map(|_| ()))
            .await
            .map_err(|e| DeobfError::Other(format!("deobfuscation task failed: {e}").into()))?
    }

    /// Instantiate a new deobfuscator with the given data
    pub fn new(data: &DeobfData) -> Result<Self, DeobfError> {
        let (rt, timer) = limited_runtime()?;
        let ctx = Context::full(&rt)?;
        ctx.with(|ctx| {
            timer.start(EVALUATE_TIME_LIMIT);
            let mut opts = EvalOptions::default();
            opts.strict = false;
            ctx.eval_with_options::<(), _>(data.sig_fn.as_bytes(), opts)?;
            let mut opts = EvalOptions::default();
            opts.strict = false;
            ctx.eval_with_options::<(), _>(data.nsig_fn.as_bytes(), opts)
        })?;
        Ok(Self {
            ctx,
            timer,
            call_limit: CALL_TIME_LIMIT,
        })
    }

    /// Deobfuscate the `s` parameter from the `signature_cipher` field
    pub fn deobfuscate_sig(&self, sig: &str) -> Result<String, DeobfError> {
        self.call(DEOBF_SIG_FUNC_NAME, sig)
    }

    /// Deobfuscate the `n` stream URL parameter to circumvent throttling
    pub fn deobfuscate_nsig(&self, nsig: &str) -> Result<String, DeobfError> {
        let res = self.call(DEOBF_NSIG_FUNC_NAME, nsig)?;
        if res.starts_with("enhanced_except_") || res.ends_with(nsig) {
            return Err(DeobfError::Other("nsig fn returned an exception".into()));
        }
        Ok(res)
    }

    /// The arguments and results are parts of signed URLs: never log them.
    fn call(&self, fn_name: &str, arg: &str) -> Result<String, DeobfError> {
        let res = self.ctx.with(|ctx| {
            // Started once this call has the engine for itself, so that
            // waiting for another call does not count.
            self.timer.start(self.call_limit);
            call_fn(&ctx, fn_name, arg)
        })?;
        if res.is_empty() {
            return Err(DeobfError::Other("the result is empty".into()));
        }
        if res.len() > MAX_RESULT_BYTES {
            return Err(DeobfError::Other("the result is too long".into()));
        }
        Ok(res)
    }
}

const DEOBF_SIG_FUNC_NAME: &str = "deobf_sig";
const DEOBF_NSIG_FUNC_NAME: &str = "deobf_nsig";

/// yt-dlp-ejs solver bundles (vendor/yt-dlp-ejs, see its README).
const EJS_LIB: &str = include_str!("../vendor/yt-dlp-ejs/lib.min.js");
const EJS_CORE: &str = include_str!("../vendor/yt-dlp-ejs/core.min.js");
/// QuickJS stack budget for the solver (meriyah recurses deeply over the
/// player AST; 1 MiB overflowed on aarch64, 2026-12-06).
const EJS_MAX_STACK_BYTES: usize = 16 * 1024 * 1024;
/// Native stack of the thread that runs the solver (must exceed the
/// QuickJS budget above).
const EJS_THREAD_STACK_BYTES: usize = 32 * 1024 * 1024;
/// Memory limit of each engine, to stop a runaway script. The solver holds the
/// syntax tree of the whole player; its real need has not been measured, so
/// this is deliberately generous.
const MAX_MEMORY_BYTES: usize = 2 * 1024 * 1024 * 1024;
/// Longest signature or `n` value (normally about 100 bytes). It is copied into
/// the URL of every stream.
const MAX_RESULT_BYTES: usize = 4 * 1024;
/// Largest preprocessed player (normally 4-5 MB). It is kept in the cache file and
/// copied for every player request.
const MAX_PREPROCESSED_BYTES: usize = 64 * 1024 * 1024;
/// Longest part of a script's error message that is repeated in ours
const MAX_MESSAGE_CHARS: usize = 300;
/// Longest run of the solver (normally a few seconds)
const SOLVE_TIME_LIMIT: Duration = Duration::from_secs(120);
/// Longest evaluation of a preprocessed player (normally under a second)
const EVALUATE_TIME_LIMIT: Duration = Duration::from_secs(30);
/// Longest run of one signature or `n` transform (normally milliseconds)
const CALL_TIME_LIMIT: Duration = Duration::from_secs(5);
/// Longest wait for a new player to be solved and checked. Longer than the limits
/// above together: it is for scripts that those cannot stop.
const EXTRACT_TIME_LIMIT: Duration = Duration::from_secs(240);

/// The deadline of the script an engine is running. The engine asks for it
/// regularly and throws an exception once it has passed.
struct RunTimer {
    created: Instant,
    /// Milliseconds after `created`
    deadline: AtomicU64,
}

impl RunTimer {
    /// Allow the script that is started next to run for `limit`
    fn start(&self, limit: Duration) {
        let deadline = self.created.elapsed().saturating_add(limit);
        self.deadline
            .store(whole_milliseconds(deadline), Ordering::Relaxed);
    }

    fn is_expired(&self) -> bool {
        whole_milliseconds(self.created.elapsed()) > self.deadline.load(Ordering::Relaxed)
    }
}

fn whole_milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// An engine with a memory limit, and the timer that limits its scripts:
/// without limit until [`RunTimer::start`] is called.
fn limited_runtime() -> Result<(Runtime, Arc<RunTimer>), rquickjs::Error> {
    let rt = Runtime::new()?;
    rt.set_memory_limit(MAX_MEMORY_BYTES);
    let timer = Arc::new(RunTimer {
        created: Instant::now(),
        deadline: AtomicU64::new(u64::MAX),
    });
    let handler_timer = Arc::clone(&timer);
    rt.set_interrupt_handler(Some(Box::new(move || handler_timer.is_expired())));
    Ok((rt, timer))
}

/// QuickJS lacks `structuredClone`, which the solver uses on its own AST
/// templates (plain objects, arrays, primitives, regexes).
const EJS_PRELUDE: &str = r#"
if (typeof globalThis.structuredClone !== "function") {
  globalThis.structuredClone = function clone(v) {
    if (v === null || typeof v !== "object") return v;
    if (v instanceof RegExp) return new RegExp(v.source, v.flags);
    if (Array.isArray(v)) return v.map(clone);
    const out = {};
    for (const k of Object.keys(v)) out[k] = clone(v[k]);
    return out;
  };
}
globalThis.require = (name) => lib.lib[name];
"#;

/// Run `work` on a thread with the stack the solver needs, and wait at most
/// `limit` for it.
///
/// The engine asks for its deadline between steps of a script, but not within one
/// built-in function: `[].indexOf.call({length: 2**53 - 1}, 1)` never gets there.
/// Such a thread cannot be stopped, so it is left behind.
fn on_solver_thread<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Result<T, DeobfError> + Send + 'static,
) -> Result<T, DeobfError> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("ejs-solver".into())
        .stack_size(EJS_THREAD_STACK_BYTES)
        .spawn(move || {
            // Fails if nobody waits any more: the result is then not needed
            let _ = sender.send(work());
        })
        .map_err(|e| DeobfError::Other(format!("ejs solver thread: {e}").into()))?;
    receiver.recv_timeout(limit).map_err(|e| match e {
        RecvTimeoutError::Timeout => DeobfError::Other("ejs solver did not stop in time".into()),
        RecvTimeoutError::Disconnected => DeobfError::Other("ejs solver thread panicked".into()),
    })?
}

/// Run the solver over the player and return its preprocessed player code (a
/// function body taking `_result` and setting `_result.n` / `_result.sig`).
/// Needs the stack of [`on_solver_thread`].
fn ejs_preprocess(player_js: &str) -> Result<String, DeobfError> {
    let (rt, timer) = limited_runtime()?;
    rt.set_max_stack_size(EJS_MAX_STACK_BYTES);
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| {
        timer.start(SOLVE_TIME_LIMIT);
        let run = || -> rquickjs::Result<Object> {
            ctx.eval::<(), _>(EJS_LIB)?;
            ctx.eval::<(), _>(EJS_PRELUDE)?;
            ctx.eval::<(), _>(EJS_CORE)?;
            ctx.globals().set("__ejs_player", player_js)?;
            ctx.eval(
                r#"(jsc.default || jsc)({type: "player", player: __ejs_player, output_preprocessed: true, requests: []})"#,
            )
        };
        let out = match run() {
            Ok(out) => out,
            Err(rquickjs::Error::Exception) => {
                // Name the JavaScript exception instead of QuickJS's generic
                // "Exception generated by QuickJS".
                let thrown = ctx.catch();
                let message = thrown
                    .as_exception()
                    .and_then(|e| e.message())
                    .or_else(|| thrown.as_string().and_then(|s| s.to_string().ok()))
                    .unwrap_or_else(|| "unknown exception".to_owned());
                return Err(script_error(&message));
            }
            Err(e) => return Err(e.into()),
        };
        let kind: String = out.get("type")?;
        if kind != "result" {
            let error: Option<String> = out.get("error")?;
            return Err(script_error(&error.unwrap_or_default()));
        }
        let pre: Option<String> = out.get("preprocessed_player")?;
        pre.filter(|p| !p.is_empty() && p.len() <= MAX_PREPROCESSED_BYTES)
            .ok_or(DeobfError::Extraction("ejs preprocessed player"))
    })
}

/// The error for a `message` from the solver. The player can choose that text, and it
/// ends up in logs: it is shortened and has no control characters.
fn script_error(message: &str) -> DeobfError {
    let message: String = message
        .chars()
        .take(MAX_MESSAGE_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    DeobfError::Other(format!("ejs solver: {message}").into())
}

/// Script that runs the preprocessed player and exposes the two functions
/// under the names [`Deobfuscator`] calls.
fn ejs_wrapper(preprocessed: &str) -> String {
    format!(
        "var __ejs_result={{n:null,sig:null}};(function(_result){{\n{preprocessed}\n}})(__ejs_result);\
         var {DEOBF_SIG_FUNC_NAME}=__ejs_result.sig;var {DEOBF_NSIG_FUNC_NAME}=__ejs_result.n;"
    )
}

/// Check both functions exist and transform a random input.
fn verify(data: &DeobfData) -> Result<(), DeobfError> {
    let deobf = Deobfuscator::new(data)?;
    let input = util::generate_content_playback_nonce();
    deobf.deobfuscate_sig(&input)?;
    deobf.deobfuscate_nsig(&input)?;
    Ok(())
}

fn call_fn(ctx: &Ctx, fn_name: &str, arg: &str) -> Result<String, rquickjs::Error> {
    let f: Function = ctx.globals().get(fn_name)?;
    f.call((arg,))
}

async fn get_player_js_url(http: &Client) -> Result<String, Error> {
    let resp = http
        .get("https://www.youtube.com/iframe_api")
        .send()
        .await?
        .error_for_status()?;
    let text = util::read_text(resp).await?;

    let player_hash_pattern =
        Regex::new(r"https:\\/\\/www\.youtube\.com\\/s\\/player\\/([a-z0-9]{8})\\/")
            .expect("the player hash pattern is a valid regex");
    let player_hash = &player_hash_pattern
        .captures(&text)
        .ok_or(DeobfError::Extraction("player hash"))?[1];

    Ok(format!(
        "https://www.youtube.com/s/player/{player_hash}/player_ias.vflset/en_US/base.js"
    ))
}

async fn get_response(http: &Client, url: &str) -> Result<String, Error> {
    let resp = http.get(url).send().await?.error_for_status()?;
    util::read_text(resp).await
}

fn get_sts(player_js: &str) -> Result<String, DeobfError> {
    let sts_pattern = Regex::new("signatureTimestamp[=:](\\d+)")
        .expect("the signature timestamp pattern is a valid regex");

    Ok(sts_pattern
        .captures(player_js)
        .ok_or(DeobfError::Extraction("sts"))?[1]
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIG_DEOBF_FUNC: &str = r#"var qB={w8:function(a){a.reverse()}}; var Rva=function(a){a=a.split("");qB.w8(a);return a.join("")};var deobf_sig=Rva;"#;

    #[test]
    fn t_get_sts() {
        assert_eq!(get_sts("x,signatureTimestamp:20393,y").unwrap(), "20393");
    }

    #[test]
    fn t_deobfuscator_runs_wrapped_code() {
        let data = DeobfData {
            js_url: String::new(),
            sig_fn: ejs_wrapper(
                "_result.sig=(a)=>a.split('').reverse().join('');_result.n=(a)=>'x'+a.slice(1);",
            ),
            nsig_fn: String::new(),
            sts: String::new(),
        };
        let deobf = Deobfuscator::new(&data).unwrap();
        assert_eq!(deobf.deobfuscate_sig("abc").unwrap(), "cba");
        assert_eq!(deobf.deobfuscate_nsig("abc").unwrap(), "xbc");
        let plain = DeobfData {
            sig_fn: SIG_DEOBF_FUNC.to_owned(),
            ..data
        };
        assert!(
            Deobfuscator::new(&plain).is_ok(),
            "code that defines only `deobf_sig` evaluates"
        );
    }

    #[test]
    fn t_simultaneous_requests_build_one_solver() {
        let slot = SolverSlot::new();
        let data = DeobfData {
            sig_fn: ejs_wrapper(
                "for(let i=0;i<1e5;i++){}_result.sig=(a)=>a+'1';_result.n=(a)=>'1'+a+'1';",
            ),
            ..DeobfData::default()
        };
        let build = || slot.get_or_build(&data).unwrap();
        let solvers = thread::scope(|scope| {
            let handles = [scope.spawn(build), scope.spawn(build), scope.spawn(build)];
            handles.map(|handle| handle.join().unwrap())
        });
        for solver in &solvers {
            assert!(
                Arc::ptr_eq(solver, &solvers[0]),
                "all threads get the same solver"
            );
        }
    }

    #[test]
    fn t_endless_script_is_stopped() {
        let data = DeobfData {
            sig_fn: ejs_wrapper("_result.sig=(a)=>{while(true){}};_result.n=(a)=>'x'+a.slice(1);"),
            ..DeobfData::default()
        };
        let mut deobf = Deobfuscator::new(&data).unwrap();
        deobf.call_limit = Duration::from_millis(50);
        assert!(
            deobf.deobfuscate_sig("abc").is_err(),
            "the endless signature function is interrupted"
        );
        deobf.call_limit = CALL_TIME_LIMIT;
        assert_eq!(
            deobf.deobfuscate_nsig("abc").unwrap(),
            "xbc",
            "the engine still works after an interruption"
        );
    }

    #[test]
    fn t_oversized_results_are_refused() {
        let data = DeobfData {
            sig_fn: ejs_wrapper(
                "_result.sig=(a)=>'x'.repeat(1e6);_result.n=(a)=>'x'.repeat(1e6)+'y';",
            ),
            ..DeobfData::default()
        };
        let deobf = Deobfuscator::new(&data).unwrap();
        assert!(deobf.deobfuscate_sig("abc").is_err(), "long signature");
        assert!(deobf.deobfuscate_nsig("abc").is_err(), "long n value");
    }

    /// An empty value would give a stream URL that the server refuses
    #[test]
    fn t_empty_results_are_errors() {
        let data = DeobfData {
            sig_fn: ejs_wrapper("_result.sig=(a)=>'';_result.n=(a)=>'';"),
            ..DeobfData::default()
        };
        let deobf = Deobfuscator::new(&data).unwrap();
        assert!(deobf.deobfuscate_sig("abc").is_err(), "empty signature");
        assert!(deobf.deobfuscate_nsig("abc").is_err(), "empty n value");
    }

    #[test]
    fn t_script_errors_are_short_and_printable() {
        let message = format!("\u{1b}[2J\n{}", "é".repeat(100_000));
        let shown = script_error(&message).to_string();
        assert!(shown.len() < 1000, "{} bytes", shown.len());
        assert!(!shown.contains(char::is_control), "{shown:?}");
    }

    #[test]
    fn t_solver_that_cannot_be_stopped_is_given_up() {
        assert_eq!(
            on_solver_thread(Duration::from_secs(60), || Ok(1)).unwrap(),
            1
        );
        // Blocks until the end of the test, like a built-in function without end
        let (release, blocked) = mpsc::channel::<()>();
        let start = Instant::now();
        let err = on_solver_thread(Duration::from_millis(50), move || {
            blocked.recv_timeout(Duration::from_secs(20)).ok();
            Ok(())
        })
        .unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long");
        assert!(err.to_string().contains("in time"), "{err}");
        drop(release);
    }

    /// One evaluated solver per player, shared across threads.
    #[test]
    fn t_shared_deobfuscator_is_reused_per_player() {
        // A slot of its own: other tests use the global one at the same time
        let slot = SolverSlot::new();
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Deobfuscator>();
        let first = DeobfData {
            js_url: "https://www.youtube.com/s/player/aaaa/base.js".to_owned(),
            sig_fn: ejs_wrapper("_result.sig=(a)=>a+'1';_result.n=(a)=>'1'+a;"),
            nsig_fn: String::new(),
            sts: "1".to_owned(),
        };
        let a = slot.get_or_build(&first).unwrap();
        let b = slot.get_or_build(&first).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "the same player reuses one solver");
        let second = DeobfData {
            js_url: "https://www.youtube.com/s/player/bbbb/base.js".to_owned(),
            sig_fn: ejs_wrapper("_result.sig=(a)=>a+'2';_result.n=(a)=>'2'+a;"),
            ..first
        };
        let c = slot.get_or_build(&second).unwrap();
        assert!(!Arc::ptr_eq(&a, &c), "a new player gets a new solver");
        assert_eq!(c.deobfuscate_sig("x").unwrap(), "x2");
        let used_elsewhere = thread::spawn(move || a.deobfuscate_sig("x").unwrap())
            .join()
            .unwrap();
        assert_eq!(
            used_elsewhere, "x1",
            "an older solver keeps working on another thread"
        );
    }
}
