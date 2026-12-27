//! Builder for the [`RustyPipe`] client

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::ClientBuilder;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::RwLock as AsyncRwLock;

use crate::cache::{CacheStorage, FileStorage, DEFAULT_CACHE_FILE};
use crate::error::Error;
use crate::param::{Country, Language};
use crate::report::{FileReporter, Reporter, DEFAULT_REPORT_DIR};
use crate::util::VisitorDataCache;

use super::client_cache::{CacheData, CacheHolder};
use super::consistency::ConsistencyTokens;
use super::po_token::{detect_botguard_bin, BotguardCfg};
use super::query::{local_tz_offset, validate_country, RustyPipeOpts};
use super::rusty_pipe::RustyPipeRef;
use super::{ClientType, RustyPipe, DEFAULT_UA};

/// Builder to construct a new RustyPipe client
pub struct RustyPipeBuilder {
    storage: DefaultOpt<Box<dyn CacheStorage>>,
    reporter: DefaultOpt<Box<dyn Reporter>>,
    n_http_retries: u32,
    timeout: DefaultOpt<Duration>,
    user_agent: Option<String>,
    default_opts: RustyPipeOpts,
    storage_dir: Option<PathBuf>,
    botguard_bin: DefaultOpt<OsString>,
    snapshot_file: Option<PathBuf>,
    po_token_cache: bool,
}

enum DefaultOpt<T> {
    Some(T),
    None,
    Default,
}

impl<T> DefaultOpt<T> {
    fn or_default<F: FnOnce() -> T>(self, f: F) -> Option<T> {
        match self {
            DefaultOpt::Some(x) => Some(x),
            DefaultOpt::None => None,
            DefaultOpt::Default => Some(f()),
        }
    }
}

impl Default for RustyPipeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl RustyPipeBuilder {
    /// Create a new [`RustyPipeBuilder`].
    ///
    /// This is the same as [`RustyPipe::builder`]
    #[must_use]
    pub fn new() -> Self {
        RustyPipeBuilder {
            default_opts: RustyPipeOpts::default(),
            storage: DefaultOpt::Default,
            reporter: DefaultOpt::Default,
            timeout: DefaultOpt::Default,
            n_http_retries: 2,
            user_agent: None,
            storage_dir: None,
            botguard_bin: DefaultOpt::Default,
            snapshot_file: None,
            po_token_cache: false,
        }
    }

    /// Create a new, configured [`RustyPipe`] instance.
    pub fn build(self) -> Result<RustyPipe, Error> {
        self.build_with_client(ClientBuilder::new())
    }

    /// Create a new, configured RustyPipe instance using a Reqwest [`ClientBuilder`].
    pub fn build_with_client(self, mut client_builder: ClientBuilder) -> Result<RustyPipe, Error> {
        let user_agent = self
            .user_agent
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(DEFAULT_UA));

        client_builder = client_builder
            .user_agent(user_agent.as_ref())
            .gzip(true)
            .brotli(true)
            .redirect(reqwest::redirect::Policy::none());

        if let Some(timeout) = self.timeout.or_default(|| Duration::from_secs(20)) {
            client_builder = client_builder.timeout(timeout);
        }

        let http = client_builder.build()?;

        let storage_dir = self.storage_dir.unwrap_or_default();

        let storage = self.storage.or_default(|| {
            let mut cache_file = storage_dir.clone();
            cache_file.push(DEFAULT_CACHE_FILE);
            Box::new(FileStorage::new(cache_file))
        });

        let mut cdata = if let Some(data) = storage.as_ref().and_then(|storage| storage.read()) {
            match serde_json::from_str::<CacheData>(&data) {
                Ok(data) => data,
                Err(e) => {
                    // Not the error's text: it may quote the login
                    tracing::error!(
                        "could not deserialize the cache (line {}, column {})",
                        e.line(),
                        e.column()
                    );
                    CacheData::default()
                }
            }
        } else {
            CacheData::default()
        };

        let cache_clients = [
            ClientType::Desktop,
            ClientType::DesktopMusic,
            ClientType::Mobile,
            ClientType::Tv,
        ]
        .into_iter()
        .map(|c| {
            (
                c,
                AsyncRwLock::new(cdata.clients.remove(&c).unwrap_or_default()),
            )
        })
        .collect::<HashMap<_, _>>();

        let updating_clients = cache_clients
            .keys()
            .map(|c| (*c, AsyncMutex::new(())))
            .collect();

        let visitor_data_cache = VisitorDataCache::new(http.clone(), 50, 20);

        let botguard = match self.botguard_bin {
            DefaultOpt::Some(botguard_bin) => Some(detect_botguard_bin(botguard_bin)?),
            DefaultOpt::None => None,
            // Only from PATH: whoever can write to the working directory must not
            // be able to choose the program
            DefaultOpt::Default => detect_botguard_bin("rustypipe-botguard".into())
                .map_err(|e| tracing::debug!("could not detect rustypipe-botguard: {e}"))
                .ok(),
        }
        .map(|(program, version)| {
            tracing::debug!(
                "rustypipe-botguard: using {} at {}",
                version,
                program.to_string_lossy()
            );

            BotguardCfg {
                program,
                version,
                snapshot_file: self.snapshot_file.unwrap_or_else(|| {
                    let mut snapshot_file = storage_dir.clone();
                    snapshot_file.push("bg_snapshot.bin");
                    snapshot_file
                }),
                po_token_cache: self.po_token_cache,
                slots: BotguardCfg::new_slots(),
            }
        });

        Ok(RustyPipe {
            inner: Arc::new(RustyPipeRef {
                http,
                storage: storage.map(Arc::from),
                reporter: self.reporter.or_default(|| {
                    let mut report_dir = storage_dir;
                    report_dir.push(DEFAULT_REPORT_DIR);
                    Box::new(FileReporter::new(report_dir))
                }),
                n_http_retries: self.n_http_retries,
                cache: CacheHolder {
                    clients: cache_clients,
                    updating_clients,
                    deobf: AsyncRwLock::new(cdata.deobf),
                    updating_deobf: AsyncMutex::new(()),
                    oauth_token: RwLock::new(cdata.oauth_token),
                    auth_cookie: RwLock::new(cdata.auth_cookie),
                    storing: AsyncMutex::new(()),
                },
                default_opts: self.default_opts,
                user_agent,
                visitor_data_cache,
                consistency_tokens: ConsistencyTokens::default(),
                botguard,
            }),
        })
    }

    /// Set the default directory to store the cachefile and reports.
    ///
    /// This option has no effect if the storage backend or reporter are manually set or disabled.
    ///
    /// **Default value**: current working directory
    #[must_use]
    pub fn storage_dir<P: Into<PathBuf>>(mut self, path: P) -> Self {
        self.storage_dir = Some(path.into());
        self
    }

    /// Add a [`CacheStorage`] backend for persisting cached information
    /// (YouTube client versions, deobfuscation code, logins) between
    /// program executions. The logins are secrets, so the storage has to be private.
    ///
    /// **Default value**: [`FileStorage`] in `rustypipe_cache.json`
    #[must_use]
    pub fn storage(mut self, storage: Box<dyn CacheStorage>) -> Self {
        self.storage = DefaultOpt::Some(storage);
        self
    }

    /// Disable cache storage
    #[must_use]
    pub fn no_storage(mut self) -> Self {
        self.storage = DefaultOpt::None;
        self
    }

    /// Add a `Reporter` to collect error details
    ///
    ///  **Default value**: [`FileReporter`] creating reports in `./rustypipe_reports`
    #[must_use]
    pub fn reporter(mut self, reporter: Box<dyn Reporter>) -> Self {
        self.reporter = DefaultOpt::Some(reporter);
        self
    }

    /// Disable the creation of report files in case of errors and warnings.
    #[must_use]
    pub fn no_reporter(mut self) -> Self {
        self.reporter = DefaultOpt::None;
        self
    }

    /// Enable a HTTP request timeout
    ///
    /// The timeout is applied from when the request starts connecting until the
    /// response body has finished.
    ///
    ///  **Default value**: 20s
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = DefaultOpt::Some(timeout);
        self
    }

    /// Disable the HTTP request timeout.
    #[must_use]
    pub fn no_timeout(mut self) -> Self {
        self.timeout = DefaultOpt::None;
        self
    }

    /// Set the maximum number of retries for YouTube requests.
    ///
    /// A request is repeated after a timeout, a serverside error, too many requests
    /// (status 429) or an answer that is incomplete or cannot be read. RustyPipe waits about
    /// 1 second before the next attempt.
    ///
    /// The wait time is tripled for subsequent attempts, up to a minute (including a bit of
    /// random jitter to be less predictable).
    ///
    /// **Default value**: 2
    #[must_use]
    pub fn n_http_retries(mut self, n_retries: u32) -> Self {
        self.n_http_retries = n_retries;
        self
    }

    /// Set the user agent used for requests to YouTube Music without a login and for
    /// fetching pages, feeds and search suggestions.
    ///
    /// The other clients have their own one: Desktop requests, and requests to YouTube Music
    /// with a login, state that of the [`BrowserProfile`](crate::client::BrowserProfile).
    ///
    /// **Default value**: `Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0`
    /// (Firefox ESR on Debian)
    #[must_use]
    pub fn user_agent<S: Into<String>>(mut self, user_agent: S) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }

    /// Set the language parameter used when accessing the YouTube API.
    ///
    /// This will change multilanguage video titles, descriptions and textual dates
    ///
    /// **Default value**: `Language::En` (English)
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn lang(mut self, lang: Language) -> Self {
        self.default_opts.lang = lang;
        self
    }

    /// Set the country parameter used when accessing the YouTube API.
    ///
    /// This will change trends and recommended content.
    ///
    /// **Default value**: `Country::Us` (USA)
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn country(mut self, country: Country) -> Self {
        self.default_opts.country = validate_country(country);
        self
    }

    /// Set the timezone and its associated UTC offset in minutes used
    /// when accessing the YouTube API.
    ///
    /// The Desktop client does not use it: it states the timezone of its
    /// [`BrowserProfile`](crate::client::BrowserProfile).
    ///
    /// **Default value**: `0` (UTC)
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn timezone<S: Into<String>>(mut self, timezone: S, utc_offset_minutes: i16) -> Self {
        self.default_opts.timezone = Some(timezone.into());
        self.default_opts.utc_offset_minutes = utc_offset_minutes;
        self
    }

    /// Access the YouTube API using the local system timezone
    ///
    /// If the local timezone could not be determined, an error is logged and RustyPipe falls
    /// back to UTC.
    ///
    /// Not used by the Desktop client, see [`RustyPipeBuilder::timezone`].
    #[must_use]
    pub fn timezone_local(self) -> Self {
        let (timezone, utc_offset_minutes) = local_tz_offset();
        self.timezone(timezone, utc_offset_minutes)
    }

    /// Generate a report on every operation.
    ///
    /// This should only be used for debugging.
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn report(mut self) -> Self {
        self.default_opts.report = true;
        self
    }

    /// Enable strict mode, causing operations to fail if there
    /// are warnings during deserialization (e.g. invalid items).
    ///
    /// This should only be used for testing.
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn strict(mut self) -> Self {
        self.default_opts.strict = true;
        self
    }

    /// Enable authentication for all requests
    ///
    /// Depending on the client type RustyPipe uses either the authentication cookie or the
    /// OAuth token to authenticate requests.
    #[must_use]
    pub fn authenticated(mut self) -> Self {
        self.default_opts.auth = Some(true);
        self
    }

    /// Disable authentication for all requests
    #[must_use]
    pub fn unauthenticated(mut self) -> Self {
        self.default_opts.auth = Some(false);
        self
    }

    /// Set the YouTube visitor data ID
    ///
    /// YouTube gives each visitor an ID, which is used for personalized recommendations.
    /// Every request names one. By default, anonymous requests pick a random ID from up to
    /// 20 that RustyPipe requested itself, and each login has an ID of its own. They are
    /// replaced over time and not stored.
    ///
    /// This option allows you to manually set the visitor data ID of your client,
    /// allowing you to get personalized recommendations or reproduce A/B tests.
    ///
    /// Note that YouTube has a rate limit on the number of requests from a single
    /// visitor, so you should not use the same vistor data cookie for batch operations.
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn visitor_data<S: Into<String>>(mut self, visitor_data: S) -> Self {
        self.default_opts.visitor_data = Some(visitor_data.into());
        self
    }

    /// Set the YouTube visitor data ID to an optional value
    ///
    /// see also [`RustyPipeBuilder::visitor_data`]
    ///
    /// **Info**: you can set this option for individual queries, too
    #[must_use]
    pub fn visitor_data_opt<S: Into<String>>(mut self, visitor_data: Option<S>) -> Self {
        self.default_opts.visitor_data = visitor_data.map(S::into);
        self
    }

    /// Disable RustyPipe Botguard
    ///
    /// By default, RustyPipe uses the `rustypipe-botguard` binary if it is available. If you want to
    /// use RustyPipe without Botguard, you can disable it.
    #[must_use]
    pub fn no_botguard(mut self) -> Self {
        self.botguard_bin = DefaultOpt::None;
        self
    }

    /// Enable RustyPipe Botguard using the given binary
    ///
    /// Botguard is required to generate PO tokens for accessing streams on browser-based clients.
    /// By default, RustyPipe uses the `rustypipe-botguard` binary if it is available.
    ///
    /// More information: <https://codeberg.org/ThetaDev/rustypipe-botguard>
    #[must_use]
    pub fn botguard_bin<S: Into<OsString>>(mut self, botguard_bin: S) -> Self {
        self.botguard_bin = DefaultOpt::Some(botguard_bin.into());
        self
    }

    /// Set the path where the rustypipe-botguard snapshot file is stored
    ///
    /// After solving a Botguard challenge, rustypipe-botguard stores its
    /// JavaScript environment in a snapshot file, so it can quickly generate additional tokens.
    ///
    /// By default the snapshot is stored in the storage_dir (Filename: bg_snapshot.bin).
    #[must_use]
    pub fn botguard_snapshot_file<P: Into<PathBuf>>(mut self, snapshot_file: P) -> Self {
        self.snapshot_file = Some(snapshot_file.into());
        self
    }

    /// Enable caching for session-bound PO tokens
    ///
    /// By default, RustyPipe calls Botguard for every player request to fetch both a
    /// content-bound and a session-bound PO token.
    ///
    /// With caching enabled, the session-bound PO tokens are stored and reused.
    /// Content-bound PO tokens are not used (they are not mandatory at the moment).
    #[must_use]
    pub fn po_token_cache(mut self) -> Self {
        self.po_token_cache = true;
        self
    }
}
