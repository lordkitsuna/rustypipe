//! The JSON body of an Innertube request, gzipped where the browser does it.
//!
//! Chrome sends every `/youtubei/v1/*` POST with `content-encoding: gzip`
//! (captures 2026-12-24 and 2026-12-27), so desktop WEB requests do the same.
//! The other clients send plain JSON.

use std::borrow::Cow;

use flate2::read::GzDecoder;
use flate2::{Compression, GzBuilder};
use reqwest::{header, Request, RequestBuilder};
use serde::Serialize;

use super::ClientType;
use crate::error::Error;

/// The gzip header's operating system byte (3 = Unix), as Chrome writes it
const GZIP_OS_UNIX: u8 = 3;

/// Compress `data` with the gzip header of the browser's requests: no file
/// name, no timestamp, default compression level.
fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;

    let mut encoder = GzBuilder::new()
        .operating_system(GZIP_OS_UNIX)
        .write(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .expect("writing to a Vec cannot fail")
}

/// Add `body` to a request made by `RustyPipeQuery::request_builder` for the
/// client `ctype`.
///
/// For the desktop client the request builder has already set the
/// `content-encoding` header, in the browser's position.
pub(super) fn add_json_body<B: Serialize + ?Sized>(
    request: RequestBuilder,
    ctype: ClientType,
    body: &B,
) -> Result<RequestBuilder, Error> {
    if ctype != ClientType::Desktop {
        return Ok(request.json(body));
    }
    let json = serde_json::to_vec(body)
        .map_err(|e| Error::Other(format!("could not serialize the request body: {e}").into()))?;
    Ok(request.body(gzip(&json)))
}

/// The text of a request's body, decompressed if necessary (for reports)
pub(super) fn body_text(request: &Request) -> Option<String> {
    use std::io::Read;

    let raw = request.body()?.as_bytes()?;
    let is_gzip = request
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|v| v == "gzip");
    let bytes = if is_gzip {
        let mut plain = Vec::new();
        GzDecoder::new(raw).read_to_end(&mut plain).ok()?;
        Cow::Owned(plain)
    } else {
        Cow::Borrowed(raw)
    };
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
