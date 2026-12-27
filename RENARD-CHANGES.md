# Changes in Renard's fork of rustypipe

This fork is upstream rustypipe 0.11.4 (tag `rustypipe/v0.11.4`,
<https://codeberg.org/ThetaDev/rustypipe>) plus the changes below. It is made for
[Renard](https://github.com/lordkitsuna/Renard) and keeps upstream's GPL-3.0
licence. `CHANGELOG.md` is upstream's own.

Patches 1 to 23 were made in Renard's vendored copy between 2026-11-06 and
2026-12-27 and are ported unchanged, one commit each (`git log --grep '^patch
21'`); 7 and 11 have a second commit for a later addition. Tests named `net_...`,
`crates/...` paths and step names like `sabr-web-6` refer to Renard's repository,
where the crate was called "rustpiped" at first.

## New in the fork

- **Upstream's later commits** (after 0.11.4) are merged: subscriber and video
  counts, albums with unavailable tracks (`TrackItem.unavailable`), an error
  instead of a panic when visitor data cannot be fetched. Upstream's untagged
  `MetadataPart` replaces patch 15, which fixed the same fault.
- **Gzipped request bodies**: desktop WEB requests send `content-encoding: gzip`
  and a gzipped JSON body like the browser's. This completes patches 21 and 23,
  whose texts below still name it as missing.
- **`get_watch` states its page as the browser does**: `clientScreen` is sent with
  `player` requests only, and the body's `referer` is the home page, like the
  `Referer` header (corrects patch 23).
- **Consistency tokens**: the token of an answer is sent back in the same login's
  later desktop requests until it expires. Kept in memory only.
- **Clicked links**: `VideoItem.watch_link` carries a link's `playerParams` and
  `clickTrackingParams`; `RustyPipeQuery::get_watch_from_link` sends them.
- **Scheduled ads**: `VideoPlayer.has_ad_slots` says that YouTube scheduled an ad. The SABR
  server then holds a web client's video back while the ad would play, for 4 to 24 seconds.
- **Explicit music**: `explicit` on `TrackItem`, `AlbumItem` and `MusicAlbum`. It is also `false`
  where YouTube does not say so: in radios and in the top result of a search.
- **Number of videos**: `ChannelItem.video_count`, where YouTube states it.
- **Tests**: `cargo test` makes no YouTube traffic; the live tests are ignored by
  default.
- **Lints**: the blanket `#![allow(warnings)]` of patch 5 is gone. Minimum Rust
  version 1.87.

### The audit of 2026-12-26

The code follows the owner's shared Rust standards (`STYLE.md`, `AGENTS.md`, the lint
tables). `client`, `client/response`, `model`, `param`, `util`, the downloader and the cli
are split into one module per concern; public paths are the same. What behaves
differently:

- **Dates**: labels such as "Friday" and "Last week" in the watch history mixed the
  calendar year with the ISO week. That panicked from 1 to 3 January 2027 and could give a
  date a year early in late December.
- **No panics on odd answers**: music headers without a track count, storyboards without
  columns, huge numbers, text ranges and protobuf lengths, short histories.
- **One unreadable field no longer costs a page**: section headers, channel links, comment
  avatars, `engagementPanels` and badge-only rows. Skipped items leave a warning in more
  places.
- **Music albums**: two tracks of the same name keep their own IDs.
- **Lists end**: an empty page that names its own token again ends the list.
- **Solver**: limits on run time and memory; it runs off the async threads, and requests
  that start together build one solver.
- **Logins**: a token refresh that ends after a logout or new login no longer undoes it. The
  cache file is written by one task at a time, to a private temporary file that is renamed.
- **Visitor data**: a continuation names the same visitor ID in its headers and body. The
  background refresh ends with its cache, and stored PO tokens are limited.
- **Botguard**: stopped after 60 seconds. The device login stops when its code expires.
- **Secrets**: cookies, tokens, visitor data and signed URLs are left out of `Debug`
  output, errors, tracing spans and the request part of reports. Report files are private
  (0600). Reports still hold the whole answer.
- **Rich text**: link URLs are escaped in HTML, and combined styles close in order.
- **`StreamFilter`**: without a track in the wanted language the original wins over a dub.
- **`validate::radio_id`** accepts the short IDs its documentation names.
- **Downloader**: file names keep dots and the video ID, repeated ranges end with an error,
  conversions write to a temporary file, ffmpeg has a time limit, and slow links no longer
  time out per chunk. Templates may be absolute or contain `..`: check untrusted ones.
- **cli**: a failed download exits with a failure code, and errors go to stderr.
- **`quick-xml` 0.43** fixes RUSTSEC-2026-0194 and RUSTSEC-2026-0195.

### Faults found by the audit and the live tests, fixed 2026-12-27

- **Logins are kept apart**: each has a visitor ID of its own while the client runs. All
  logins and anonymous requests drew from one pool before. Checking a cookie and signed-in
  YouTube Music requests name the same browser as other requests with that cookie. Mobile
  requests have the right origin, and no request has two `Cookie` headers. Later pages of a
  signed-in channel or search are signed in too.
- **Age-restricted videos**: `player_from_clients` asks the client that wanted a login again
  with the login. "The page needs to be reloaded", which the TV client gets for most videos
  without a login, leads to the next client.
- **Nothing waits for a fetch**: storing a logout, or requests while a client version is
  fetched. API requests are repeated after a timeout, and `n_http_retries(0)` means none.
- **Limits**: answers up to 64 MiB, a report folder up to 1000 files or 512 MiB (nothing is
  deleted), 5 seconds for the version of rustypipe-botguard, which is no longer looked for in
  the working directory.
- **Links**: only http(s) links are clickable in `to_html` and `to_markdown`. Visitor data and
  continuation tokens are left out of `Debug` output of the models.
- **Channels**: sorting of videos, Shorts and live streams works with YouTube's present
  tokens. A header that cannot be read is an error of its own.
- **Lists**: shows, courses and albums are playlists; private videos give no warning, unknown
  kinds of items do. Playlists without videos have 0, and keep their count on later pages.
- **Texts**: links and styles that overlap; start times such as `1m30s` in links.
- **Video details**: number of comments from its new place.
- **YouTube Music**: all results of the main search with artists and views, more shelves of the
  charts, and the history's next page from the right client (only a short history was tried). The
  `subscriber_count` of artists in lists is the monthly audience, which YouTube states instead.
- **Request bodies**: `videoId` and other names in camel case in the last three that were not.
- **Downloader**: goes on after a broken connection. **cli**: `--report-dir` works together
  with `--report`; feeds as NewPipe or OPML files are an error.
- The crate `ress` is gone.

Known: YouTube removed the trending page, so `trending()` only returns an error. Mobile and
desktop clients get SABR without stream URLs. The iOS client gets live streams over SABR only,
and without a PO token its stream URLs do not serve a whole file. `subscriptions()` returns an
error (HTTP 500 from YouTube) for an account without any subscriptions.

`notes/PAGE_FIELDS.md` lists which fields of the page's requests are sent and
which are not.

### The security audit of 2026-12-27

Against a forged or damaged answer, another user of the same computer, and visitors of
a server that uses the crate.

Logins and tokens:

- **Cache file**: written through a new file with a random name, so a planted link cannot
  redirect the login. A damaged cache is not quoted in the log.
- **One request, one login**: a request keeps the client-wide cookie it was started with,
  even if that is replaced meanwhile.
- **Logins without a user ID** (`datasyncId` is `||`) are refused instead of sharing
  visitor data and tokens.
- **PO tokens** are only added to googlevideo.com and youtube.com URLs.
- **Continuation tokens** no longer appear in logs, error texts or report names, nor the
  DRM session, license request and parameters in reports. `Debug` of `WatchLink` hides
  its values.
- **Signed-in lists**: channel playlists, radios, comments and replies fetched with a
  login are continued with it; `Paginator<Comment>::next` then needs the login.

Links and addresses:

- **Stream, SABR and manifest URLs** must be https.
- **Rich text**: `to_markdown` percent-encodes link targets and escapes a `!` before a
  link, so a link cannot add other links or images.
- **`ChannelInfo.links`** has only http(s) links.
- **IDs**: `resolve_string` refuses malformed IDs in an answer, as `resolve_url` did; both
  return `ExtractionError::WrongResult`. The channel ID in the RSS address is encoded.

Limits:

- **Player script**: given up after 240 s if its time limit cannot stop it; limits on the
  size of its results and on its time for one answer (10 s).
- **Player code that could not be fetched** is requested again after a minute, not after
  24 hours; code that cannot be read, after an hour.
- **Storyboards**: specifications over 8 KiB, framesets of more than 2000 pages and more
  than 10 framesets are left out.
- **Texts** with very many style or link runs are read in one pass and reserve no memory
  beyond the text.
- **Lists**: `extend_all`, `extend_limit` and artist albums stop after 50 empty pages in a
  row; artist albums also after 200 pages.
- **rustypipe-botguard**: at most 8 programs run at once; more requests wait up to 60 s.
- **Login server**: its answers have the 64 MiB limit too. **Reports** are written in large
  pieces. **Language codes** over 35 bytes are refused.

Programs and tools:

- **Downloader**: streams, covers and redirects only from public https addresses; no signed
  URL in `Referer`; ffmpeg is told the input format; links at temporary files are not
  followed; `Debug` of the 403 error hides the visitor data.
- **Command line**: control characters in titles, comments and errors do not reach the
  terminal.
- **Code generator**: the test file downloader removes the caller's IP address and reads
  the account only with `--user-data`; the locale generator refuses names that would
  become code.
- **Recorded answers** in `testfiles/`, `notes/` and the snapshots hold no IP address of
  the person who recorded them.
- **`Cargo.lock`** is tracked, and upstream's workflows for Forgejo are gone: GitHub does
  not run them.
- **Commit hooks, `Justfile` and the approvals check** hardened;
  dependency upgrades are not merged without a person.

### The correctness audit of 2026-12-27

Whether the code is used, does what it says, and says so when it leaves data out.

Player:

- **Audio tracks**: language and type are read also without stream URLs (SABR). Before, a
  dub could be taken for the original.
- **`StreamFilter`**: the limits for bitrate, framerate and resolution hold for surround
  sound, 60 fps videos and streams with picture and sound. The default track and unchanged
  volume are preferred.
- **`player_from_clients`** asks the next client if the player code cannot be used, and such
  answers are reported.
- **Streams**: unknown quality names no longer hide a stream; an answer whose streams cannot
  be read is an error; SABR URLs of livestreams are transformed and checked, too.
- **Subtitles**: automatic ones are recognised in every language. **DRM**: a refused license
  names its status.

Pages:

- **YouTube Music**: subscribers of artists in charts and the library, channels of podcasts
  and of artists' playlists, the year of saved albums, unavailable tracks in the middle of an
  album, related items without related tracks, the history from its third page on. Sections
  that cannot be read leave a warning.
- **Channels and playlists**: the number of videos in older headers, the channel of playlists
  in lists, the date of ended livestreams that was taken for a number of views.
- **Subscription feed**: includes the Shorts of its shelf, which have no channel or date.
- **Comments, a channel's playlists and radios** are continued with the visitor data of their
  page.
- **Unreadable view counts and continuations** give a warning instead of 0 views or the end of
  the list. The `count` of a last page has only the items of the wanted kind.

Requests:

- **`get_watch`** reads its English answer as English, whatever language is set. Dates of
  desktop answers use the timezone that was sent, that of the `BrowserProfile`; `timezone()`
  has no effect on desktop requests.
- **Repeats and errors**: an answer that arrives only in part is fetched again. A redirect of
  an API request or a playback report is an error, as is a refused visitor data request
  (`HttpStatus`, so a 429 can be recognised).
- **Links**: Shorts, live streams and embeds keep their ID and start time; handles with a dot
  are not taken for URLs; parameters of other links stay as written. Lyrics and related IDs
  that end in a number are valid.

Logins and cache:

- A logout or login is stored even if the caller stops waiting. Checking a cookie completes a
  login from the cache of rustypipe 0.9 to 0.11.0. A login keeps its visitor ID if no new one
  can be fetched. A cache file that cannot be read is logged.

Texts and numbers:

- **Dates** with an unknown word are not read, instead of getting a made-up month.
- **Assamese**: billions were read as hundred thousands.
- **Texts**: no added spaces after links; italic text and plain strings of the older format;
  Markdown escapes `&` and keeps spaces outside of its style marks.

Programs and tools:

- **Downloader**: partial files are kept apart by video and stream size, so two videos with
  the same file name are not mixed; those of older versions are not resumed. A missing
  picture, sound, tag or cover gives a warning. `path_precheck` knows Dolby files.
- **Command line**: `--limit` works for channel playlists and channel search; incomplete lists
  and skipped videos are named; options that would have no effect are refused; `--audio` takes
  AAC or Opus; output that cannot be written is an error.
- **Code generator**: collected numbers reach the dictionary, words from other sources stay.
- **Live tests** that could not fail now can. The examples in `README.md` compile.

## Patches 1 to 23

1. `RustyPipeQuery::playlist` maps playlist videos from the first browse
   response's `twoColumnBrowseResultsRenderer > tab > sectionListRenderer >
   itemSectionRenderer > playlistVideoListRenderer`. YouTube no longer puts
   the videos there, so the mapping fails with `InvalidData("itemSectionRenderer
   empty")`. NewPipeExtractor instead reads the metadata from that browse
   response and fetches the first page of videos with a **second browse
   request** using a continuation token built as protobuf
   `80226972 = { 2 = "VL" + playlist_id, 3 = "CADCBgIIAA%3D%3D", 35 = playlist_id }`,
   URL-safe base64 + URL-encoded; items arrive in
   `onResponseReceivedActions[0]` (`reloadContinuationItemsCommand` /
   `appendContinuationItemsAction`).

2. `ChannelTab::Playlists` still uses the old tab parameter
   (`EglwbGF5bGlzdHMgAQ%3D%3D`, decodes to field 2 "playlists" + old field 4
   = 1), which returns 0 items; the newer form NewPipe uses is
   `EglwbGF5bGlzdHPyBgQKAkIA` (matching rustypipe's own Videos/Shorts/Live
   variants).

3. The last continuation item in list browse responses is now a
   `continuationItemViewModel` (NewPipe reads the token at
   `continuationItemViewModel.continuationCommand.innertubeCommand.continuationCommand.token`),
   but rustypipe's `YouTubeListItem` only knows `continuationItemRenderer`, so
   the token was silently dropped and `next` was `None`.

4. `comment avatar fallback`: YouTube no longer sends
   `commentEntityPayload.avatar`; the comment author avatar is now a plain URL
   string at `commentEntityPayload.author.avatarThumbnailUrl` (e.g.
   `...=s88-c-k-c0x00ffffff-no-rj`), but rustypipe only reads `avatar.image`
   (serde default = empty), so every comment avatar came back empty.
   Fallback: when `avatar.image` is empty, use the author's
   `avatarThumbnailUrl` as a one-element thumbnail list with
   width = height = the `=s<NN>` size from the URL.
5. `silence upstream warnings`: added `#![allow(warnings)]` at the crate
   root so registry-era lints inside the vendor copy don't pollute our
   clippy runs. Lint-only change, no behaviour change.
6. `music album playlist ID`: `AlbumItem` (model) now carries
    `playlist_id: Option<String>`, the album's playlist ID (`OLAK5uy_...`),
    because Piped/LibreTube open albums as `/playlist?list=<playlist id>`
    while rustypipe only stored the browse ID (`MPREb_...`). In music search
    list items the ID is read from
    `overlay.musicItemThumbnailOverlayRenderer.content.
    musicPlayButtonRenderer.playNavigationEndpoint.watchPlaylistEndpoint.
    playlistId` (present on all 20 album items in 0.11.4
    `testfiles/music_search/albums.json`); other `AlbumItem` construction
    sites (album page) set `None`.

7. `lockup item durations`: `LockupViewModel` thumbnails (channel videos,
   playlist videos, related streams) no longer carry their length badge in
   `thumbnailOverlayBadgeViewModel.thumbnailBadges[*].thumbnailBadgeViewModel`
   (the old path above; still parsed as the first attempt, now optional). The
   current shape puts it in
   `thumbnailBottomOverlayViewModel.badges[*].thumbnailBadgeViewModel` (same
   `text` + `badgeStyle` inside the badge view model). `map_lockup` now reads
   any badge of either shape: first `text` that parses as a length becomes
   `VideoItem.duration`; `is_live`/`is_upcoming` only on positive evidence
   (badge text `LIVE`/`LIVE NOW`/`Upcoming` or a badge style containing
   `LIVE`/`UPCOMING`). `VideoItem.duration = None` stays `None` for live and
   upcoming items (callers map it to the Piped `-1` convention).

   Restored 2026-12-11 (lib-6): the `VideoItem` literal in `map_lockup` had
   gone back to `is_live: false` / `is_upcoming: false`, dropping the badge
   evidence (lost in a merge); channel Live tabs never marked live streams.
   `net_channel_live_tab_marks_live_streams` fails without the fix.

8. `SABR inputs`: the player response now exposes everything a SABR client
   needs. `StreamingData` gained `server_abr_streaming_url` (the signed
   `serverAbrStreamingUrl` googlevideo endpoint) and `PlayerConfig` gained
   `media_common_config.media_ustreamer_request_config.
   videoPlaybackUstreamerConfig` (a base64url blob); both are copied onto
   `VideoPlayer` as `Option<String>`. Per format, `Format` gained
   `last_modified` (string, microseconds since epoch) and `xtags`, copied
   onto `VideoStream`/`AudioStream` as `last_modified` / `xtags` (falling
   back to the URL `xtags` query parameter rustypipe already decodes). All
   new response and model fields are `#[serde(default)]` so storage cached
   by an older rustypipe still deserializes. Both `VideoPlayer` fields are
   signed, session-bound secrets: never log them, and rustpiped strips them
   from its public Piped JSON. Parsing is tested against
   `testfiles/player/sabr_fields_redacted.json` (redacted capture, 2026-11-30;
   `audioTrack`/`xtags` added by hand because the captured video is
   single-audio). Side fix: `src/client/response/video_item.rs`'s test module
   now imports the `pub(crate)` badge/view-model types explicitly — without
   it the vendored crate's own `cargo test --lib` did not compile.

9. `Innertube client identity`: `client::innertube_client_identity(ClientType)`
   (and the `InnertubeClientIdentity` struct) expose the exact
   `context.client` values (name, numeric `clientName` id, version, OS name
   and version, device model) and user agent that a player request sends
   for that client type, so side protocols echoing a player response (SABR)
   present the same identity as the producing client instead of keeping
   private copies. `RustyPipeQuery::user_agent` now delegates its
   constant-derived branches to the same source. Additive only.

10. `player-JS solver` (yt-sabr-4c, 2026-12-06, owner-approved): the regex
   deobfuscator no longer matched YouTube's player ("could not extract sig
   fn name"), which blocked every web-family client. `DeobfData::extract_fns`
   now runs the vendored yt-dlp-ejs solver (`vendor/yt-dlp-ejs/`, see its
   README) in QuickJS on its own 32 MiB-stack thread (via `spawn_blocking`,
   tokio `rt` feature added) and caches its preprocessed player in
   `sig_fn` (defines `deobf_sig` + `deobf_nsig`; `nsig_fn` stays empty);
   the result is verified once before caching. The old regex extractors and
   their tests were removed. `rquickjs` 0.9.0 → 0.15.0 (the 0.9 engine took
   517 s per player in the solver, 0.15 about 5 s). Also in
   `client/player.rs`: a response with `serverAbrStreamingUrl` and URL-less
   formats is complete (no "no adaptive stream URLs" retry) and keeps those
   formats with an empty URL (`StreamsMapper::sabr_only`), and the SABR
   URL's `n` parameter gets the same transform as a format URL's
   (`StreamsMapper::map_sabr_url`; untransformed it answers 403).

11. `per-call credentials` (yt-patch-1, 2026-12-06): upstream keeps ONE
   login (cookie or OAuth token) per client, so one user's cookie would be
   every user's. New public `client::UserAuthCookie` (caller-owned cookie;
   `new` from a `Cookie` header value, `from_cookie_txt` from a Netscape
   file; serde-transparent so a resolved cookie can be stored; `Debug`
   shows only the length) and `RustyPipeQuery::user_auth_cookie(&cookie)`.
   While a query carries one, web-client requests use it (cookie +
   SAPISIDHASH + session headers) whenever auth is on for the query, and
   NO client-wide credential is ever used: `auth_enabled` /
   `auth_enabled_clients` report web clients only, an authenticated TV
   request fails with `NoLogin` instead of sending the client-wide OAuth
   token, and the PO-token identity is the cookie's own datasync ID.
   `RustyPipe::user_auth_resolve_cookie` resolves its session headers (one
   request to youtube.com; fails when YouTube does not see a login).
   Nothing about it is cached or written to storage. Existing calls behave
   as before (`auth_cookie_override` is `None` by default). Offline tests
   in `client::tests` (`per_call_*`, `client_wide_cookie_*`,
   `user_auth_cookie_debug_and_validation`) build real requests with
   pre-seeded client versions and inspect the headers.
   (12-08) `UserAuthCookie::datasync_id()` returns the resolved login's
   full datasync ID (`user||` or `channel||user`) so rustpiped can mint the
   signed-in session's PO token for SABR.

12. `shared solver` (2026-12-06): every web-client player request built a
   fresh QuickJS runtime and re-evaluated the 4+ MB preprocessed player
   (0.3-0.8 s of CPU, synchronously on the async thread mapping the
   response). `Deobfuscator::shared` keeps one evaluated solver per player
   (keyed by js_url, sts, code lengths and a hash of the code) in a
   process-wide slot and hands out `Arc`s; `StreamsMapper` holds an
   `Arc<Deobfuscator>`. rquickjs gains its `parallel` feature (Send + Sync
   contexts that lock the runtime per call; no new crate — it only enables
   tokio's multi-thread runtime, already in the tree). Test:
   `t_shared_deobfuscator_is_reused_per_player`.

13. `clip urls` (clips-1, 2026-12-06): `navigation/resolve_url` answers a
   `/clip/<id>` URL with a WATCH endpoint (the clipped video), which the
   resolver rejected ("No browse ID"). `ResolvedUrl::map_response` now maps
   a watch endpoint to `UrlTarget::Video` (with its start time). Used by
   rustpiped's `GET /clips/{id}`; live tests in
   `crates/extractor/tests/live_clips.rs`.

14. `members-only badge` (lib-2, 2026-12-11): `VideoItem.is_members_only`
   (`#[serde(default)]`), set from `BADGE_STYLE_TYPE_MEMBERS_ONLY` on a
   `videoRenderer`'s badges and from `badgeViewModel.badgeStyle ==
   "BADGE_MEMBERS_ONLY"` on lockup metadata rows (the shapes NewPipeExtractor
   and yt-dlp read; "members first" videos carry the same badge). Unit tests
   in `video_item.rs` (`lockup_members_only_badge_is_read`,
   `video_renderer_members_only_badge_is_read`).

15. `metadata part keys` (ux-1, 2026-12-20): `MetadataPart` was an
   externally tagged enum, so a part with sibling keys next to `text`
   (`enableTruncation` on the channel handle, `accessibilityLabel` on the
   subscriber count) failed to parse and `VecSkipError` dropped it. The
   channel header then read `[[], ["407 videos"]]` and reported the video
   count as subscribers. The part now deserializes through
   `MetadataPartFields` (`text` or `avatarStack`, other keys ignored).
   Covered by `net_channel_subscriber_count_is_not_the_video_count`
   in `crates/extractor/tests/live_channel.rs`.

16. `collaboration owner` (ux-1, 2026-12-20): on a collaboration video the
   `videoOwnerRenderer` has no `title`/`thumbnail`, only an
   `attributedTitle` ("A and B", whose tap dialog lists each collaborator)
   and an `avatarStack`. The renderer failed to parse, so the watch page
   ended in `InvalidData("could not find secondary_info")`. `title` and
   `thumbnail` are now optional; without a title the owner is the whole
   `attributedTitle` text linked to the first collaborator's channel, and
   the avatar is the first of the stack. Covered by
   `net_streams_collaboration_video_names_its_uploader` in
   `crates/extractor/tests/live_streams.rs`.
17. `channel video stats row` (ux-4, 2026-12-20): on a channel's own
   Videos tab the `lockupViewModel` has a single metadata row ("8.6M views
   · 5 days ago"; the channel is implicit). It was read as the channel row,
   leaving views and date empty. A single row whose first part parses as a
   count is now the stats row, and the page's channel fills in. Covered by
   `net_channel_uploads_have_views_and_dates` in
   `crates/extractor/tests/live_channel.rs`.
18. `shorts lockup fields` (ux-4, 2026-12-20): `shortsLockupViewModel` lost
   `thumbnail` (now `thumbnailViewModel.thumbnailViewModel.image`) and
   `overlayMetadata.secondaryText` (now `secondRow.metadataParts`). Every
   item failed to parse, so the Shorts tab was empty. Both forms are read.
   Covered by `net_channel_shorts_tab_lists_shorts` in
   `crates/extractor/tests/live_channel.rs`.
19. `visionos client` (fix-2, 2026-12-21): new `ClientType::VisionOs`
   (Innertube `VISIONOS`, clientName 101, version 1.02, the values
   YouTube.js uses) on `www.youtube.com/youtubei/v1`, with plain stream
   URLs (no deobfuscation). YouTube now serves `IOS` stream URLs for only
   about the first minute without a PO token; `VISIONOS` URLs serve the
   whole file. `ClientInfo` gains `deviceMake`; `platform` is left out
   when empty (YouTube rejects `""`; every older client sets one).
   Covered by `net_plain_stream_urls_serve_the_whole_file` in
   `crates/extractor/tests/live_streams_ranges.rs`.
20. `audio size optional` (fix-2, 2026-12-21): an audio format without
   `contentLength` failed the whole player response ("no audio content
   length"); seen on an hour-long video from every client. The size is now
   0 with a warning; players use the index range.
21. `browser-like WEB requests` (sabr-web-6, 2026-12-25): every desktop
   WEB request presents one browser (`BrowserProfile`, stated by Renard's
   session keeper from its Chromium via `set_browser_profile`; default:
   Chrome 159 on Linux from capture 2026-12-24). The request carries the
   browser's header set (client hints, `device-memory`, `sec-fetch-*`,
   `X-Goog-Visitor-Id`, `X-Origin`, `X-Youtube-Bootstrap-Logged-In`, one
   `Cookie` header), the browser's `Authorization` (one hash per API
   cookie, covering the login's user id, `_u`), its `context.client`
   (screen, window, time zone, browser name and version, in its field
   order) and, for the player, its playback context. Not copied: the
   gzipped request body (no compression crate in rustypipe) and the page's
   own context values (`configInfo`, `deviceExperimentId`, `rolloutToken`,
   `remoteHost`).
22. `playback reports` (yt-watch-reports, 2026-12-27): the player response's
   `playbackTracking.videostatsPlaybackUrl` / `videostatsWatchtimeUrl` base
   URLs are kept as `VideoPlayer.playback_tracking` (with a fresh content
   playback nonce; `Debug` redacted; dropped unless both are present), and
   `RustyPipeQuery::send_playback_report` sends one report: a GET from the
   `BrowserProfile` browser with the query's login cookie, only to
   `https://*.youtube.com`, adding the page's identity parameters (`c`,
   `cver`, `cplayer`, `cbr`, `cbrver`, `cos`, `cplatform`, `hl`, `cr`) the
   URL lacks; its errors never carry the URL. yt-dlp's "mark watched" uses
   the same two URLs as plain GETs.
23. `get_watch` (yt-get-watch, 2026-12-27): `RustyPipeQuery::get_watch`
   fetches a video's player and watch-next data in one desktop WEB
   `/youtubei/v1/get_watch` request, as the browser does for every video it
   navigates to (capture 2026-12-27: its watch page never calls `player`;
   the 12-24 `player` calls were hover previews). Body `{context,
   playerRequest, watchNextRequest}` in the browser's field order (no
   `params`, which comes from the clicked link; `racyCheckOk`/
   `contentCheckOk` true); the answer, a JSON array of parts, maps through
   the existing `Player` and `VideoDetails` mappers.
   `get_watch_request_layout` returns the body text for layout tests. Not
   copied: the gzipped body (no compression crate in rustypipe).
