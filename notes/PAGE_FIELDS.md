# Fields of the page's requests

Which parts of the browser's desktop WEB requests this crate sends. Compared with
two signed-in Chrome captures (2026-12-24 and 2026-12-27), by key names, lengths
and equality only. "Confirmed" means the value was found in an earlier answer of
the same capture.

## Sent

| Field | Source | Evidence |
|---|---|---|
| gzipped body, `content-encoding` | made here | all 104 captured `/youtubei/v1/*` POSTs |
| `playerRequest.params` | the clicked item's `watchEndpoint.playerParams` | confirmed; absent when the link has none (4 of 6 `get_watch`) |
| `context.clickTracking` | `clickTrackingParams` of the same command | confirmed in all 4 clicks whose list was captured |
| `context.request.consistencyTokenJars` | newest `responseContext.consistencyTokenJar` of the login, for 600 s, else `[]` | confirmed (`feedback`, `get_watch` answers) |

`params` and `clickTracking` are only sent if the caller uses
`get_watch_from_link` with a link from an answer to the same login. For `next` and
`browse` continuations the browser also sends the continuation's own
`clickTrackingParams`; that is reachable but not done.

The page starts with a token without `expirationSeconds` that is in no earlier
answer. It is not sent.

## Not sent

| Field | What is known |
|---|---|
| `client.configInfo.coldHashData`, `hotHashData` | later values come from `log_event` answers (`responseContext.globalConfigGroup`), which this crate never requests; the first ones are in no captured answer |
| `client.configInfo.appInstallData`, `coldConfigData` | in no captured JSON answer |
| `client.deviceExperimentId`, `client.rolloutToken` | in no captured JSON answer |
| `client.remoteHost` | in no captured JSON answer; the viewer's address as YouTube sees it |
| `client.mainAppWebInfo.pwaInstallabilityStatus` | `PWA_INSTALLABILITY_STATUS_CAN_BE_INSTALLED` in every captured `get_watch`; states what the browser itself found |
| `context.adSignalsInfo` | 17 values the page's JS reads from its window (`dt`, `u_tz`, `u_his`, `brdim`, `bih`, `biw`, ...). `BrowserProfile` has only some of them; the rest would be invented |
| PO token of the page's own attestation | from the page's BotGuard run. The crate sends its own token |

Both captures lack the HTML of the page. The values that are "in no captured JSON
answer" probably arrive in its embedded configuration, which the crate already
downloads once per login (`user_auth_resolve_cookie`), but that is **not
confirmed**. One look at the key names in a live page would settle it.

## For keeper-fetch

A request made by the keeper's Chromium has all of these by itself. Still needed
from outside: the clicked link (`WatchLink`), if the keeper should look like it
clicked an item. The mappers can be used for its answer unchanged once there is a
way to hand them an answer that was fetched elsewhere; today they only run on
requests the crate makes.

## Differences left on purpose

- `racyCheckOk` and `contentCheckOk` are `true`; the browser sends `false` until
  the viewer confirms a content warning.
- The gzip bytes come from another deflate implementation than Chrome's, so the
  compressed size can differ slightly. The gzip header is the same.
