# Switching Renard to this fork

Prepared on 2026-12-27 in Renard's branch `rustypipe-fork`, after the owner agreed. The
steps are kept as a record.

Before: check `vendor/rustypipe/PATCHES.md` in Renard for patches after 23 and
port them here first.

1. `Cargo.toml`: remove `[patch.crates-io]` with its comment and
   `exclude = ["vendor"]`. In `[workspace.dependencies]`:
   `rustypipe = { git = "https://github.com/lordkitsuna/rustypipe", rev = "<commit>" }`.
2. Remove `vendor/` (rustypipe and yt-dlp-ejs; the fork carries both) and update
   `Cargo.lock`. No crate is added; packages only the vendored copy needed go away.
3. `crates/extractor/src/rusty_pipe_extractor.rs`, test
   `the_get_watch_body_is_laid_out_like_the_browsers`: the expected `referer` is
   `https://www.youtube.com/`. The old value was wrong, see "New in the fork" in
   `RENARD-CHANGES.md`. The fork has the same test, so it can also go.
4. Docs: the `vendor/rustypipe/` line and the note on its tests in `AGENTS.md`;
   `docs/ARCHITECTURE.md`, `docs/dev-environment.md`,
   `docs/inventory/sabr-wire.md` and the other files that
   `git grep -n 'vendor/\|PATCHES'` lists. `HISTORY.md` entries stay as they are.
   Remove `docs/rustypipe-fork/`.
5. If Renard uses `deny.toml`: allow the git source, and note that the crate's
   licence field is `GPL-3.0`.
6. Run all of Renard's checks. The network tests need the owner's yes first.

Tried on 2026-12-26 with Renard e5620d2 and the fork as a path dependency:
`cargo check --workspace --all-targets` passes without a source change, and of the
extractor's offline tests only the one in step 3 fails.

Afterwards, as its own change: pass `VideoItem.watch_link` from the list the
viewer clicked in to `get_watch_from_link`. Until then Renard's requests have
neither `params` nor `clickTracking`.
