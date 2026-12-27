//! Offline tests of the requests the client builds, and live ones of what it extracts

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use reqwest::Request;
use rstest::rstest;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use tracing_test::traced_test;

use crate::cache::CacheStorage;
use crate::error::{AuthError, Error};
use crate::model::{
    AlbumItem, Lyrics, MusicArtist, MusicCharts, MusicGenre, MusicGenreItem, MusicItem,
    MusicRelated, MusicSearchResult, WatchLink,
};
use crate::param::Language;
use crate::util::tests::TESTFILES;

use super::client_cache::{CacheEntry, ClientData};
use super::login_cookie::AuthCookie;
use super::oauth::OauthToken;
use super::playback_report;
use super::request_body;
use super::request_context::QBody;
use super::response;
use super::{
    get_watch_request_layout, ClientType, MapRespCtx, MapRespOptions, MapResponse, OauthDeviceCode,
    PoToken, QBrowse, RustyPipe, RustyPipeQuery, UserAuthCookie, WebPage, CONSENT_COOKIE,
};

// ── Per-call credentials — offline ──────────────────────
// Fake cookie values only; nothing here is a credential.

const USER_COOKIE: &str = "SAPISID=user-sapisid; SID=user-sid";
const GLOBAL_COOKIE: &str = "SAPISID=global-sapisid; SID=global-sid";

/// A client with no storage whose web client versions are pre-seeded,
/// so building a request needs no network.
async fn offline_client() -> RustyPipe {
    let rp = RustyPipe::builder()
        .no_storage()
        .no_botguard()
        .build()
        .unwrap();
    for ctype in [
        ClientType::Desktop,
        ClientType::DesktopMusic,
        ClientType::Mobile,
        ClientType::Tv,
    ] {
        *rp.inner.cache.clients[&ctype].write().await = CacheEntry::from(ClientData {
            version: "2.20990101.00.00".to_owned(),
        });
    }
    rp
}

fn set_global_credentials(rp: &RustyPipe) {
    *rp.inner.cache.auth_cookie.write().unwrap() = Some(AuthCookie::new(GLOBAL_COOKIE.to_owned()));
    *rp.inner.cache.oauth_token.write().unwrap() = Some(OauthToken {
        access_token: "global-access".to_owned(),
        refresh_token: "global-refresh".to_owned(),
        expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
    });
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().get(name).and_then(|v| v.to_str().ok())
}

/// Every `Cookie` header value; HTTP allows one
fn cookies(req: &Request) -> Vec<&str> {
    req.headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect()
}

/// The headers of the browser's requests in its order (Renard's
/// `sabr-wire.md`, "Browser identity", capture 2026-12-24).
const BROWSER_HEADERS: [&str; 33] = [
    "accept",
    "accept-language",
    "authorization",
    "content-encoding",
    "content-type",
    "cookie",
    "device-memory",
    "origin",
    "priority",
    "referer",
    "sec-ch-dpr",
    "sec-ch-ua",
    "sec-ch-ua-arch",
    "sec-ch-ua-bitness",
    "sec-ch-ua-form-factors",
    "sec-ch-ua-full-version",
    "sec-ch-ua-full-version-list",
    "sec-ch-ua-mobile",
    "sec-ch-ua-model",
    "sec-ch-ua-platform",
    "sec-ch-ua-platform-version",
    "sec-ch-ua-wow64",
    "sec-ch-viewport-width",
    "sec-fetch-dest",
    "sec-fetch-mode",
    "sec-fetch-site",
    "user-agent",
    "x-goog-authuser",
    "x-goog-visitor-id",
    "x-origin",
    "x-youtube-bootstrap-logged-in",
    "x-youtube-client-name",
    "x-youtube-client-version",
];

#[tokio::test]
async fn desktop_requests_send_a_gzipped_body_like_the_browser() {
    let rp = offline_client().await;
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let query = rp.query().user_auth_cookie(&cookie).authenticated();
    let context = query
        .get_context(ClientType::Desktop, true, "visitor", WebPage::default())
        .await;
    let body = QBody {
        context,
        body: QBrowse {
            browse_id: "FEwhat_to_watch",
        },
    };
    let request = query
        .request_builder(ClientType::Desktop, "browse", Some("visitor"))
        .await
        .unwrap();
    let request = request_body::add_json_body(request, ClientType::Desktop, &body)
        .unwrap()
        .build()
        .unwrap();

    let names = request
        .headers()
        .keys()
        .map(|name| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, BROWSER_HEADERS);
    assert_eq!(header(&request, "content-encoding"), Some("gzip"));

    let sent = request.body().and_then(|b| b.as_bytes()).unwrap();
    assert_eq!(
        sent[..10],
        [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3],
        "the gzip header of the captured requests"
    );
    assert_eq!(
        request_body::body_text(&request).unwrap(),
        serde_json::to_string(&body).unwrap()
    );
}

/// Captures 2026-12-24 and 2026-12-27: only `player` requests (hover
/// previews) carry `clientScreen`; `get_watch` and `next` do not.
#[tokio::test]
async fn only_the_player_context_has_a_client_screen() {
    let rp = offline_client().await;
    let query = rp.query();
    for (client_screen, expected) in [(None, None), (Some("WATCH"), Some("WATCH"))] {
        let page = WebPage {
            path: Some("/watch?v=dQw4w9WgXcQ"),
            client_screen,
            ..WebPage::default()
        };
        let context = query
            .get_context(ClientType::Desktop, true, "visitor", page)
            .await;
        let context = serde_json::to_value(&context).unwrap();
        let client = &context["client"];
        assert_eq!(
            client.get("clientScreen").and_then(|v| v.as_str()),
            expected
        );
        assert_eq!(
            client["originalUrl"],
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }
}

/// `clickTracking` follows `request` (capture 2026-12-27) and is left out
/// if the request follows no link.
#[tokio::test]
async fn the_clicked_link_is_the_last_part_of_the_context() {
    let rp = offline_client().await;
    let query = rp.query();
    for (click_tracking_params, expected_end) in [
        (
            Some("click"),
            r#""internalExperimentFlags":[]},"clickTracking":{"clickTrackingParams":"click"}}"#,
        ),
        (None, r#""internalExperimentFlags":[]}}"#),
    ] {
        let page = WebPage {
            click_tracking_params,
            ..WebPage::default()
        };
        let context = query
            .get_context(ClientType::Desktop, true, "visitor", page)
            .await;
        let json = serde_json::to_string(&context).unwrap();
        assert!(json.ends_with(expected_end), "{json}");
    }
}

/// The numbers and dates of an answer are read in the language it was asked for in
#[tokio::test]
async fn answers_are_read_in_the_language_of_the_request() {
    let rp = offline_client().await;
    let query = rp.query().lang(Language::De);
    for unlocalized in [false, true] {
        let context = query
            .get_context(
                ClientType::Desktop,
                !unlocalized,
                "visitor",
                WebPage::default(),
            )
            .await;
        let context = serde_json::to_value(&context).unwrap();
        let options = MapRespOptions {
            unlocalized,
            ..MapRespOptions::default()
        };
        let read = query
            .map_context(ClientType::Desktop, "", &options, "visitor")
            .unwrap();
        assert_eq!(
            context["client"]["hl"],
            serde_json::to_value(read.lang).unwrap(),
            "unlocalized: {unlocalized}"
        );
    }
}

/// Dates such as "Today" are read in the timezone the request stated
#[tokio::test]
async fn answers_are_read_in_the_timezone_of_the_request() {
    let rp = offline_client().await;
    let query = rp.query().timezone("Europe/Berlin", 60);
    for ctype in [
        ClientType::Desktop,
        ClientType::DesktopMusic,
        ClientType::Mobile,
        ClientType::Tv,
        ClientType::Android,
        ClientType::Ios,
        ClientType::VisionOs,
    ] {
        let context = query
            .get_context(ctype, true, "visitor", WebPage::default())
            .await;
        let context = serde_json::to_value(&context).unwrap();
        let read = query
            .map_context(ctype, "", &MapRespOptions::default(), "visitor")
            .unwrap();
        assert_eq!(
            context["client"]["utcOffsetMinutes"],
            read.utc_offset.whole_minutes(),
            "{ctype:?}"
        );
    }
}

/// `context.request` of a desktop query, as JSON text
async fn request_context(query: &RustyPipeQuery) -> String {
    let context = query
        .get_context(ClientType::Desktop, true, "visitor", WebPage::default())
        .await;
    serde_json::to_string(&context.request).unwrap()
}

/// The token of an answer goes into the same login's next requests, in the
/// browser's position (captures 2026-12-24 and 2026-12-27), and into nobody
/// else's.
#[tokio::test]
async fn consistency_tokens_are_sent_back_by_their_login_only() {
    let rp = offline_client().await;
    let login = |user: &str| {
        let mut cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
        cookie.0.user_syncid = Some(user.to_owned());
        rp.query().user_auth_cookie(&cookie).authenticated()
    };
    let none = r#"{"useSsl":true,"consistencyTokenJars":[],"internalExperimentFlags":[]}"#;
    assert_eq!(request_context(&login("alice")).await, none);

    login("alice").store_consistency_token(
        r#"[{"responseContext":{"consistencyTokenJar":
        {"encryptedTokenJarContents":"token","expirationSeconds":"600"}}}]"#,
    );
    assert_eq!(
        request_context(&login("alice")).await,
        concat!(
            r#"{"useSsl":true,"consistencyTokenJars":[{"encryptedTokenJarContents":"token","#,
            r#""expirationSeconds":"600"}],"internalExperimentFlags":[]}"#,
        )
    );
    assert_eq!(request_context(&login("bob")).await, none);
    assert_eq!(request_context(&rp.query()).await, none);
}

/// A click on the home page: the body and the header name the same page
/// (capture 2026-12-24).
#[tokio::test]
async fn get_watch_names_the_same_referer_in_header_and_body() {
    let rp = offline_client().await;
    let request = rp
        .query()
        .request_builder(ClientType::Desktop, "get_watch", None)
        .await
        .unwrap()
        .build()
        .unwrap();
    let body: serde_json::Value =
        serde_json::from_str(&get_watch_request_layout("dQw4w9WgXcQ", "20802")).unwrap();
    let playback = &body["playerRequest"]["playbackContext"]["contentPlaybackContext"];
    assert_eq!(playback["referer"].as_str(), header(&request, "referer"));
    assert_eq!(playback["currentUrl"], "/watch?v=dQw4w9WgXcQ");
}

#[tokio::test]
async fn other_clients_send_plain_json() {
    let rp = offline_client().await;
    let body = QBrowse {
        browse_id: "FEwhat_to_watch",
    };
    for ctype in [ClientType::Mobile, ClientType::Tv, ClientType::Ios] {
        let request = rp
            .query()
            .request_builder(ctype, "browse", Some("visitor"))
            .await
            .unwrap();
        let request = request_body::add_json_body(request, ctype, &body)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(header(&request, "content-encoding"), None, "{ctype:?}");
        let expected = r#"{"browseId":"FEwhat_to_watch"}"#;
        assert_eq!(request_body::body_text(&request).unwrap(), expected);
        let sent = request.body().and_then(|b| b.as_bytes()).unwrap();
        assert_eq!(sent, expected.as_bytes(), "{ctype:?}");
    }
}

#[tokio::test]
async fn per_call_cookie_replaces_the_client_wide_cookie() {
    let rp = offline_client().await;
    set_global_credentials(&rp);
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let query = rp.query().user_auth_cookie(&cookie).authenticated();
    let req = query
        .request_builder(ClientType::Desktop, "player", None)
        .await
        .unwrap()
        .build()
        .unwrap();
    let sent = cookies(&req);
    assert!(sent.contains(&USER_COOKIE), "{sent:?}");
    assert!(!sent.contains(&GLOBAL_COOKIE), "{sent:?}");
    assert!(header(&req, "authorization").is_some_and(|v| v.starts_with("SAPISIDHASH ")));
}

#[tokio::test]
async fn web_requests_have_one_cookie_header_and_one_origin() {
    let rp = offline_client().await;
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let signed_in = rp.query().user_auth_cookie(&cookie).authenticated();
    for (ctype, origin) in [
        (ClientType::Desktop, "https://www.youtube.com"),
        (ClientType::DesktopMusic, "https://music.youtube.com"),
        (ClientType::Mobile, "https://m.youtube.com"),
    ] {
        for (query, expected) in [(&rp.query(), CONSENT_COOKIE), (&signed_in, USER_COOKIE)] {
            let request = query
                .request_builder(ctype, "browse", None)
                .await
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(cookies(&request), [expected], "{ctype:?}");
            assert_eq!(header(&request, "origin"), Some(origin));
            assert_eq!(request.url().origin().ascii_serialization(), origin);
        }
    }
}

/// Requests of different logins must not name the same visitor
#[tokio::test]
async fn each_login_has_a_visitor_of_its_own() {
    let rp = offline_client().await;
    set_global_credentials(&rp);
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let per_call = rp.query().user_auth_cookie(&cookie);
    let keys = [
        rp.query().authenticated().login_key(ClientType::Desktop),
        rp.query().authenticated().login_key(ClientType::Tv),
        per_call
            .clone()
            .authenticated()
            .login_key(ClientType::Desktop),
    ];
    for (i, key) in keys.iter().enumerate() {
        assert!(key.is_some(), "login {i} has no key");
        assert!(!keys[..i].contains(key), "login {i} shares its key");
    }
    // These requests carry no login
    assert_eq!(per_call.login_key(ClientType::Desktop), None);
    let signed_in = per_call.authenticated();
    assert_eq!(signed_in.login_key(ClientType::Ios), None);
}

/// Storing the cache (after a logout, for example) does not wait for a fetch
#[tokio::test]
async fn an_update_blocks_neither_the_cache_nor_requests() {
    let rp = offline_client().await;
    let expired = serde_json::json!({
        "last_update": "2000-01-01T00:00:00Z",
        "data": { "version": "2.20980101.00.00" },
    });
    let cache = &rp.inner.cache;
    *cache.clients[&ClientType::Desktop].write().await = serde_json::from_value(expired).unwrap();
    let _fetching = cache.updating_clients[&ClientType::Desktop].lock().await;
    let _solving = cache.updating_deobf.lock().await;

    let version = tokio::time::timeout(Duration::from_secs(5), async {
        rp.store_cache().await;
        rp.get_client_version(ClientType::Desktop).await
    })
    .await
    .expect("nothing waits for the update");
    assert_eq!(version, "2.20980101.00.00");
}

#[tokio::test]
async fn per_call_cookie_never_falls_back_to_the_oauth_token() {
    let rp = offline_client().await;
    set_global_credentials(&rp);
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let query = rp.query().user_auth_cookie(&cookie).authenticated();
    assert!(!query.auth_enabled(ClientType::Tv));
    assert!(query.auth_enabled(ClientType::Mobile));
    assert!(!query.auth_enabled(ClientType::Ios));
    assert_eq!(
        query
            .auth_enabled_clients(&[ClientType::Tv, ClientType::Ios, ClientType::Desktop])
            .collect::<Vec<_>>(),
        vec![ClientType::Desktop]
    );
    let err = query
        .request_builder(ClientType::Tv, "player", None)
        .await
        .expect_err("an authenticated TV request with a per-call cookie must fail");
    assert!(matches!(err, Error::Auth(AuthError::NoLogin)), "{err:?}");
}

#[tokio::test]
async fn per_call_cookie_unused_when_unauthenticated() {
    let rp = offline_client().await;
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let query = rp.query().user_auth_cookie(&cookie);
    let req = query
        .request_builder(ClientType::Desktop, "player", None)
        .await
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(cookies(&req), vec![CONSENT_COOKIE]);
    assert!(header(&req, "authorization").is_none());
    assert!(!query
        .clone()
        .unauthenticated()
        .auth_enabled(ClientType::Desktop));
}

#[tokio::test]
async fn client_wide_cookie_still_works_without_a_per_call_cookie() {
    let rp = offline_client().await;
    set_global_credentials(&rp);
    let req = rp
        .query()
        .authenticated()
        .request_builder(ClientType::Desktop, "player", None)
        .await
        .unwrap()
        .build()
        .unwrap();
    assert!(cookies(&req).contains(&GLOBAL_COOKIE));
}

/// A continuation is asked for with the visitor data of its first page, even if
/// the query has its own; the context of the body names the same.
#[tokio::test]
async fn header_and_body_name_the_same_visitor() {
    let rp = offline_client().await;
    let query = rp.query().visitor_data("query");
    for (ctype, name) in [
        (ClientType::Desktop, "x-goog-visitor-id"),
        (ClientType::Mobile, "x-goog-eom-visitor-id"),
    ] {
        for (of_request, expected) in [(Some("page"), "page"), (None, "query")] {
            let request = query
                .request_builder(ctype, "browse", of_request)
                .await
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(header(&request, name), Some(expected), "{ctype:?}");
        }
    }
}

/// If YouTube cannot be asked for its version, the last one it stated is used,
/// not the much older built-in one.
#[tokio::test]
async fn an_expired_client_version_is_better_than_the_built_in_one() {
    let rp = offline_client().await;
    let expired = serde_json::json!({
        "last_update": "2000-01-01T00:00:00Z",
        "retry_at": "9999-01-01T00:00:00Z",
        "failed_version": crate::VERSION,
        "data": { "version": "2.20990101.00.00" },
    });
    *rp.inner.cache.clients[&ClientType::Desktop].write().await =
        serde_json::from_value(expired).unwrap();
    let version = rp.get_client_version(ClientType::Desktop).await;
    assert_eq!(version, "2.20990101.00.00");
}

/// A request without an answer is repeated as often as set, also not at all
#[tokio::test]
async fn requests_are_repeated_after_a_timeout() {
    for n_retries in [0, 1] {
        // Accepts connections, but never answers
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let rp = RustyPipe::builder()
            .no_storage()
            .no_botguard()
            .timeout(Duration::from_millis(200))
            .n_http_retries(n_retries)
            .build()
            .unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let request = rp.inner.http.get(url).build().unwrap();
        let err = rp.http_request_after_timeouts(&request).await.unwrap_err();
        assert!(err.is_timeout(), "{err:?}");

        listener.set_nonblocking(true).unwrap();
        let connections = std::iter::from_fn(|| listener.accept().ok()).count();
        assert_eq!(connections, n_retries as usize + 1);
    }
}

/// A local server that gives each connection the next of `answers`; returns its address
fn answering_server(answers: &'static [&'static str]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    thread::spawn(move || {
        for answer in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let read = stream.read(&mut [0; 4096]).unwrap();
            assert_ne!(read, 0, "a request was sent");
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    url
}

/// The connection is lost in the middle of the first answer
#[tokio::test]
async fn requests_are_repeated_after_half_an_answer() {
    let url = answering_server(&[
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhe",
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
    ]);
    let rp = offline_client().await;
    let request = rp.inner.http.get(url).build().unwrap();
    assert_eq!(rp.http_request_txt(&request).await.unwrap(), "hello");
}

/// Redirects are not followed
#[tokio::test]
async fn a_redirected_playback_report_has_not_arrived() {
    let url = answering_server(&[
        "HTTP/1.1 302 Found\r\nLocation: /other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ]);
    let rp = offline_client().await;
    let request = rp.inner.http.get(url).build().unwrap();
    let answer = rp.http_request_estatus(&request).await;
    let err = playback_report::report_result(answer).unwrap_err();
    assert!(matches!(err, Error::HttpStatus(302, _)), "{err:?}");
}

/// A storage that notices when two writes overlap
#[derive(Default)]
struct SlowStorage {
    writing: AtomicBool,
    overlapped: Arc<AtomicBool>,
}

impl CacheStorage for SlowStorage {
    fn write(&self, _data: &str) {
        if self.writing.swap(true, Ordering::SeqCst) {
            self.overlapped.store(true, Ordering::SeqCst);
        }
        thread::sleep(Duration::from_millis(100));
        self.writing.store(false, Ordering::SeqCst);
    }

    fn read(&self) -> Option<String> {
        None
    }
}

#[test]
fn the_cache_is_stored_by_one_task_at_a_time() {
    let storage = SlowStorage::default();
    let overlapped = Arc::clone(&storage.overlapped);
    let rp = RustyPipe::builder()
        .storage(Box::new(storage))
        .no_botguard()
        .build()
        .unwrap();
    let threads: Vec<_> = (0..3)
        .map(|_| {
            let rp = rp.clone();
            thread::spawn(move || tokio_test::block_on(rp.store_cache()))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert!(!overlapped.load(Ordering::SeqCst), "two writes overlapped");
}

/// A refresh that ends after a logout or a new login must not bring the old
/// login back, nor remove the new one.
#[tokio::test]
async fn the_answer_to_an_old_login_does_not_replace_the_current_one() {
    let rp = offline_client().await;
    set_global_credentials(&rp);
    let cache = &rp.inner.cache;
    let token = |refresh_token: &str| OauthToken {
        access_token: "refreshed".to_owned(),
        refresh_token: refresh_token.to_owned(),
        expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
    };
    let current = || cache.oauth_token().map(|token| token.access_token);

    cache.replace_oauth_token("another", Some(token("another")));
    assert_eq!(current().as_deref(), Some("global-access"));
    cache.replace_oauth_token("another", None);
    assert_eq!(current().as_deref(), Some("global-access"));

    cache.replace_oauth_token("global-refresh", Some(token("global-refresh")));
    assert_eq!(current().as_deref(), Some("refreshed"));
    cache.replace_oauth_token("global-refresh", None);
    assert_eq!(current(), None);
    cache.replace_oauth_token("global-refresh", Some(token("global-refresh")));
    assert_eq!(current(), None, "logged out");
}

#[tokio::test]
async fn per_call_cookie_is_not_cached_or_stored() {
    let rp = offline_client().await;
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let query = rp.query().user_auth_cookie(&cookie).authenticated();
    let request = query
        .with_fixed_login(ClientType::Desktop)
        .request_builder(ClientType::Desktop, "browse", None)
        .await
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(cookies(&request), [USER_COOKIE]);
    assert!(rp.inner.cache.auth_cookie.read().unwrap().is_none());
}

/// The client-wide logins and PO tokens must not reach a log through `{:?}`
#[test]
fn logins_and_tokens_are_not_shown_in_debug_output() {
    let time = OffsetDateTime::now_utc();
    let mut cookie = AuthCookie::new("secret".to_owned());
    cookie.user_syncid = Some("secret".to_owned());
    let token = OauthToken {
        access_token: "secret".to_owned(),
        refresh_token: "secret".to_owned(),
        expires_at: time,
    };
    let po_token = PoToken {
        po_token: "secret".to_owned(),
        valid_until: time,
    };
    let device_code: OauthDeviceCode = serde_json::from_value(serde_json::json!({
        "device_code": "secret",
        "user_code": "ABC-DEF",
        "expires_in": 1800,
        "interval": 5,
        "verification_url": "https://www.google.com/device",
    }))
    .unwrap();
    let debug = format!("{cookie:?} {token:?} {po_token:?} {device_code:?}");
    assert!(!debug.contains("secret"), "{debug}");
    assert!(debug.contains("ABC-DEF"), "{debug}");
}

#[test]
fn user_auth_cookie_debug_and_validation() {
    let cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    let debug = format!("{cookie:?}");
    assert!(
        !debug.contains("sapisid") && !debug.contains("SID="),
        "{debug}"
    );
    assert!(!cookie.has_session_headers());
    assert!(UserAuthCookie::new("  ").is_err());
    let txt = ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tx\n";
    let from_txt = UserAuthCookie::from_cookie_txt(txt).unwrap();
    assert_eq!(from_txt.0.cookie, "SAPISID=x");
}

/// A cache whose content cannot be read
struct DamagedCache;

impl CacheStorage for DamagedCache {
    fn write(&self, _data: &str) {}

    fn read(&self) -> Option<String> {
        Some(r#"{"auth_cookie":"SID=SECRET"}"#.to_owned())
    }
}

#[test]
#[traced_test]
fn a_damaged_cache_is_not_quoted_in_the_log() {
    RustyPipe::builder()
        .storage(Box::new(DamagedCache))
        .no_reporter()
        .no_botguard()
        .build()
        .unwrap();
    assert!(logs_contain("could not deserialize the cache"));
    assert!(!logs_contain("SECRET"));
}

#[test]
fn a_watch_link_hides_its_values() {
    let link = WatchLink::new(Some("SECRET".to_owned()), Some("SECRET".to_owned()));
    let debug = format!("{link:?}");
    assert!(!debug.contains("SECRET"), "{debug}");
}

/// The client-wide login may be replaced while a request is under way
#[test]
fn a_request_keeps_its_login() {
    let client = RustyPipe::builder()
        .no_storage()
        .no_reporter()
        .no_botguard()
        .build()
        .unwrap();
    let log_in = |user: &str| {
        let mut cookie = UserAuthCookie::new(USER_COOKIE).unwrap().0;
        cookie.user_syncid = Some(user.to_owned());
        client.inner.cache.set_auth_cookie(cookie);
    };

    log_in("first");
    let query = client.query().authenticated();
    let request = query.with_fixed_login(ClientType::Desktop);
    log_in("second");
    let login = |query: &RustyPipeQuery| query.login_key(ClientType::Desktop);
    assert_eq!(login(&request).as_deref(), Some("first||"));
    assert_eq!(login(&query).as_deref(), Some("second||"));

    let anonymous = client.query().unauthenticated();
    let request = anonymous.with_fixed_login(ClientType::Desktop);
    assert_eq!(login(&request), None);
}

#[test]
fn user_auth_cookie_datasync_id_has_the_page_form() {
    let mut cookie = UserAuthCookie::new(USER_COOKIE).unwrap();
    assert_eq!(cookie.datasync_id(), None, "unknown before resolving");
    cookie.0.user_syncid = Some("user".to_owned());
    assert_eq!(cookie.datasync_id().as_deref(), Some("user||"));
    cookie.0.channel_syncid = Some("channel".to_owned());
    assert_eq!(cookie.datasync_id().as_deref(), Some("channel||user"));
}

// 1.20240506.01.00-canary_control_1.20240508.01.01
// 1.20240508.01.01-canary_experiment_1.20240506.01.00
fn get_major_version(version: &str) -> u32 {
    let parts = version.split('.').collect::<Vec<_>>();
    assert!(parts.len() >= 4, "version: {version}");
    parts[0].parse().unwrap()
}

#[rstest]
#[case(ClientType::Desktop, 2)]
#[case(ClientType::DesktopMusic, 1)]
#[case(ClientType::Mobile, 2)]
#[case(ClientType::Tv, 1)]
#[tokio::test]
#[ignore = "talks to YouTube"]
async fn extract_desktop_client_version(#[case] client_type: ClientType, #[case] major: u32) {
    let rp = RustyPipe::new();
    let version = rp.extract_client_version(client_type).await.unwrap();
    assert!(get_major_version(&version) >= major);
}

#[tokio::test]
#[ignore = "talks to YouTube"]
async fn get_visitor_data() {
    let rp = RustyPipe::new();
    let visitor_data = rp.query().get_visitor_data(true).await.unwrap();

    assert!(
        visitor_data.starts_with("Cg") && visitor_data.len() > 23,
        "invalid visitor data: {visitor_data}"
    );
}

#[tokio::test]
#[ignore = "talks to YouTube"]
async fn get_po_token() {
    let rp = RustyPipe::builder().build().unwrap();
    let ident = "Cgt4eDYyVVJveGQtbyiLyvu8BjIKCgJERRIEEgAgKw==";
    let po_token = rp.query().get_po_token(ident).await.unwrap();

    let token_bts = data_encoding::BASE64URL
        .decode(po_token.po_token.as_bytes())
        .unwrap();
    assert_eq!(token_bts.len(), ident.len() + 74);
    assert!(
        po_token.valid_until > OffsetDateTime::now_utc() + time::Duration::minutes(30),
        "valid until {}",
        po_token.valid_until
    )
}

// ── Answers that can be read only in part — offline ─────

/// Maps a recorded answer with one more section, and returns the warnings
fn map_with_section<R: MapResponse<T> + DeserializeOwned, T>(
    file: &str,
    sections: &str,
    id: &str,
    section: serde_json::Value,
) -> Vec<String> {
    let json = std::fs::read_to_string(TESTFILES.join(file)).unwrap();
    let mut answer: serde_json::Value = serde_json::from_str(&json).unwrap();
    answer
        .pointer_mut(&format!("{sections}/sectionListRenderer/contents"))
        .and_then(serde_json::Value::as_array_mut)
        .expect("the answer has sections")
        .push(section);
    let response: R = serde_json::from_value(answer).unwrap();
    match response.map_response(&MapRespCtx::test(id)) {
        Ok(map_res) => map_res.warnings,
        Err(e) => panic!("{file}: {e}"),
    }
}

/// A part of a page that is missing because it could not be read must not look like a page
/// without that part
#[test]
fn unreadable_music_sections_leave_a_warning() {
    const TAB: &str = "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content";
    const SEARCH: &str = "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content";
    const ARTIST: &str = "UClmXPfaYhXOYsNn_QUyheWQ";
    type Search = MusicSearchResult<MusicItem>;

    let unreadable = || serde_json::json!({"musicCarouselShelfRenderer": {"unreadable": true}});
    let unknown = || serde_json::json!({"newRenderer": {}});
    let search_shelf = || serde_json::json!({"musicShelfRenderer": {"unreadable": true}});
    let no_grid = || serde_json::json!({"gridRenderer": {"unreadable": true}});

    let artist = "music_artist/artist_default.json";
    let pages = [
        map_with_section::<response::MusicArtist, MusicArtist>(artist, TAB, ARTIST, unreadable()),
        map_with_section::<response::MusicCharts, MusicCharts>(
            "music_charts/charts_US.json",
            TAB,
            "",
            unreadable(),
        ),
        map_with_section::<response::MusicGenres, Vec<MusicGenreItem>>(
            "music_genres/genres.json",
            TAB,
            "",
            no_grid(),
        ),
        map_with_section::<response::MusicGenre, MusicGenre>(
            "music_genres/genre_default.json",
            TAB,
            "",
            unreadable(),
        ),
        map_with_section::<response::MusicNew, Vec<AlbumItem>>(
            "music_new/albums_default.json",
            TAB,
            "",
            no_grid(),
        ),
        map_with_section::<response::MusicSearch, Search>(
            "music_search/main_default.json",
            SEARCH,
            "",
            search_shelf(),
        ),
        map_with_section::<response::MusicRelated, MusicRelated>(
            "music_details/related.json",
            "/contents",
            "",
            unreadable(),
        ),
        map_with_section::<response::MusicLyrics, Lyrics>(
            "music_details/lyrics.json",
            "/contents",
            "",
            serde_json::json!({"musicDescriptionShelfRenderer": {"unreadable": true}}),
        ),
    ];
    for (i, warnings) in pages.iter().enumerate() {
        assert_eq!(warnings.len(), 1, "page {i}: {warnings:?}");
    }

    let warnings =
        map_with_section::<response::MusicArtist, MusicArtist>(artist, TAB, ARTIST, unknown());
    assert!(warnings.is_empty(), "other kinds are normal: {warnings:?}");
}
