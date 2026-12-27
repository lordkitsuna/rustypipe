//! Fetching streams in chunks, with resumption of partial files

use std::borrow::Cow;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};

use futures_util::stream::{self, StreamExt, TryStreamExt};
#[cfg(feature = "indicatif")]
use indicatif::ProgressBar;
use once_cell::sync::Lazy;
use rand::Rng;
use regex::Regex;
use reqwest::{header, Client, Url};
use rustypipe::model::{AudioCodec, VideoCodec};
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt;

use crate::error::{DownloadError, Result};
use crate::util;

const CHUNK_SIZE_MIN: u64 = 9_000_000;
const CHUNK_SIZE_MAX: u64 = 10_000_000;

#[allow(dead_code)]
pub(crate) struct StreamDownload {
    pub(crate) file: PathBuf,
    pub(crate) url: String,
    pub(crate) audio_codec: Option<AudioCodec>,
    pub(crate) video_codec: Option<VideoCodec>,
}

pub(crate) async fn download_streams(
    downloads: Vec<StreamDownload>,
    http: &Client,
    user_agent: &str,
    #[cfg(feature = "indicatif")] pb: Option<ProgressBar>,
) -> Result<Vec<StreamDownload>> {
    stream::iter(downloads.iter().map(Ok))
        .try_for_each_concurrent(2, |d| {
            #[cfg(feature = "indicatif")]
            let pb = pb.clone();
            async move {
                download_single_file(
                    &d.url,
                    &d.file,
                    http,
                    user_agent,
                    #[cfg(feature = "indicatif")]
                    pb,
                )
                .await
            }
        })
        .await?;

    Ok(downloads)
}

async fn download_single_file(
    url: &str,
    output: &Path,
    http: &Client,
    user_agent: &str,
    #[cfg(feature = "indicatif")] pb: Option<ProgressBar>,
) -> Result<()> {
    // Check if file is already downloaded
    let output_path: PathBuf = output.into();

    if output_path.exists() {
        return Ok(());
    }

    let mut extension = OsString::from(output_path.extension().unwrap_or_default());
    extension.push(".part");
    let output_path_tmp = output_path.with_extension(extension);
    let mut offset: u64 = 0;
    let mut size: Option<u64> = None;

    // If the url is from googlevideo, extract file size from clen parameter
    let (url_base, url_params) =
        util::url_to_params(url).map_err(|e| DownloadError::Other(e.to_string().into()))?;
    let is_gvideo = url_base
        .as_str()
        .ends_with(".googlevideo.com/videoplayback");
    if is_gvideo {
        size = url_params.get("clen").and_then(|s| s.parse::<u64>().ok());
    }

    // Check if file is partially downloaded
    if output_path_tmp.exists() {
        let file_size = output_path_tmp.metadata()?.len();

        let res = http
            .head(url.to_owned())
            .header(header::USER_AGENT, user_agent)
            .header(header::RANGE, "bytes=0-0")
            .send()
            .await?
            .error_for_status()?;

        let cr_header = res
            .headers()
            .get(header::CONTENT_RANGE)
            .ok_or(DownloadError::Progressive(Cow::Borrowed(
                "Did not get Content-Range header",
            )))?
            .to_str()
            .map_err(|_| {
                DownloadError::Progressive(
                    "could not convert Content-Range header to string".into(),
                )
            })?;

        let (_, original_size) = parse_cr_header(cr_header)?;

        match file_size.cmp(&original_size) {
            Ordering::Less => {
                // Partially downloaded
                size = Some(original_size);
                offset = file_size;

                #[cfg(feature = "indicatif")]
                if let Some(pb) = &pb {
                    pb.inc_length(original_size);
                    pb.inc(offset);
                }
            }
            Ordering::Equal => {
                // Already downloaded
                fs::rename(output_path_tmp, output_path).await?;
                return Ok(());
            }
            Ordering::Greater => {
                // WTF?
                return Err(DownloadError::Other(
                    format!(
                        "Already downloaded file {} is larger than original",
                        output_path_tmp.to_str().unwrap_or_default()
                    )
                    .into(),
                ));
            }
        }
    }

    tracing::debug!("downloading {} to {}", url, output.to_string_lossy());

    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&output_path_tmp)
        .await?;

    let gvideo_size = size.filter(|_| is_gvideo);
    let res = if let Some(size) = gvideo_size {
        download_chunks_by_param(
            http,
            &mut file,
            url,
            size,
            offset,
            user_agent,
            #[cfg(feature = "indicatif")]
            pb,
        )
        .await
    } else {
        download_chunks_by_header(
            http,
            &mut file,
            url,
            size,
            offset,
            user_agent,
            #[cfg(feature = "indicatif")]
            pb,
        )
        .await
    };

    drop(file);
    if let Err(e) = res {
        // Remove temporary file if nothing was downloaded (e.g. 403 error)
        if std::fs::metadata(&output_path_tmp)
            .map(|md| md.len() == 0)
            .unwrap_or_default()
        {
            _ = std::fs::remove_file(&output_path_tmp);
        }
        return Err(e);
    }

    fs::rename(&output_path_tmp, &output_path).await?;
    Ok(())
}

// Use the HTTP range header to download a stream in chunks.
// This is the standardized method that works on all web servers,
// but I have observed throttling using this method.
async fn download_chunks_by_header(
    http: &Client,
    file: &mut File,
    url: &str,
    size: Option<u64>,
    offset: u64,
    user_agent: &str,
    #[cfg(feature = "indicatif")] pb: Option<ProgressBar>,
) -> Result<()> {
    let mut offset = offset;
    let mut size = size;

    loop {
        let range = get_download_range(offset, size);
        tracing::debug!("Fetching range {}-{}", range.start, range.end);

        let res = http
            .get(url.to_owned())
            .header(header::USER_AGENT, user_agent)
            .header(header::ORIGIN, "https://www.youtube.com")
            .header(header::REFERER, "https://www.youtube.com/")
            .header(
                header::RANGE,
                format!("bytes={}-{}", range.start, range.end),
            )
            .send()
            .await?
            .error_for_status()?;

        if res.content_length().unwrap_or_default() == 0 {
            return Err(DownloadError::Progressive(
                format!("empty chunk {}-{}", range.start, range.end).into(),
            ));
        }

        // Content-Range: bytes 0-100/451368980
        let cr_header = res
            .headers()
            .get(header::CONTENT_RANGE)
            .ok_or(DownloadError::Progressive(Cow::Borrowed(
                "Did not get Content-Range header",
            )))?
            .to_str()
            .map_err(|_| {
                DownloadError::Progressive(
                    "could not convert Content-Range header to string".into(),
                )
            })?;

        let (parsed_offset, parsed_size) = parse_cr_header(cr_header)?;

        offset = parsed_offset + 1;
        if size.is_none() {
            size = Some(parsed_size);
            #[cfg(feature = "indicatif")]
            if let Some(pb) = &pb {
                pb.inc_length(parsed_size);
            }
        }

        tracing::debug!("Retrieving chunks...");
        let mut stream = res.bytes_stream();
        while let Some(item) = stream.next().await {
            // Retrieve chunk.
            let mut chunk = item?;
            #[cfg(feature = "indicatif")]
            if let Some(pb) = &pb {
                pb.inc(chunk.len() as u64);
            }
            file.write_all_buf(&mut chunk).await?;
        }

        if offset >= size.unwrap() {
            break;
        }
    }
    Ok(())
}

// Use the `range` url parameter to download a stream in chunks.
// This ist used by YouTube's web player. The file size
// must be known beforehand (it is included in the stream url).
#[allow(clippy::too_many_arguments)]
async fn download_chunks_by_param(
    http: &Client,
    file: &mut File,
    url: &str,
    size: u64,
    offset: u64,
    user_agent: &str,
    #[cfg(feature = "indicatif")] pb: Option<ProgressBar>,
) -> Result<()> {
    let mut offset = offset;
    #[cfg(feature = "indicatif")]
    if let Some(pb) = &pb {
        pb.inc_length(size);
    }

    loop {
        let range = get_download_range(offset, Some(size));
        tracing::debug!("Fetching range {}-{}", range.start, range.end);

        let urlp =
            Url::parse_with_params(url, [("range", &format!("{}-{}", range.start, range.end))])
                .map_err(|e| DownloadError::Progressive(format!("url parsing: {e}").into()))?;

        let res = http
            .get(urlp)
            .header(header::USER_AGENT, user_agent)
            .header(header::ORIGIN, "https://www.youtube.com")
            .header(header::REFERER, "https://www.youtube.com/")
            .send()
            .await?
            .error_for_status()?;

        let clen = res.content_length().unwrap_or_default();
        if clen == 0 {
            return Err(DownloadError::Progressive(
                format!("empty chunk {}-{}", range.start, range.end).into(),
            ));
        }

        let mut stream = res.bytes_stream();
        while let Some(item) = stream.next().await {
            // Retrieve chunk.
            let mut chunk = item?;
            #[cfg(feature = "indicatif")]
            if let Some(pb) = &pb {
                pb.inc(chunk.len() as u64);
            }
            file.write_all_buf(&mut chunk).await?;
        }

        offset += clen;
        tracing::debug!("offset inc by {}, new: {}", clen, offset);
        if offset >= size {
            break;
        }
    }
    Ok(())
}

fn get_download_range(offset: u64, size: Option<u64>) -> Range<u64> {
    let mut rng = rand::rng();
    let chunk_size = rng.random_range(CHUNK_SIZE_MIN..CHUNK_SIZE_MAX);
    let mut chunk_end = offset + chunk_size;

    if let Some(size) = size {
        chunk_end = chunk_end.min(size - 1);
    }

    Range {
        start: offset,
        end: chunk_end,
    }
}

fn parse_cr_header(cr_header: &str) -> Result<(u64, u64)> {
    static PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"bytes (\d+)-(\d+)/(\d+)").unwrap());

    let captures = PATTERN.captures(cr_header).ok_or_else(|| {
        DownloadError::Progressive(
            format!("Content-Range header '{cr_header}' does not match pattern").into(),
        )
    })?;

    Ok((
        captures.get(2).unwrap().as_str().parse().map_err(|_| {
            DownloadError::Progressive("could not parse range header number".into())
        })?,
        captures.get(3).unwrap().as_str().parse().map_err(|_| {
            DownloadError::Progressive("could not parse range header number".into())
        })?,
    ))
}
