//! Fetching streams in chunks, with resumption of partial files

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
use reqwest::{header, Client, Response, Url};
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt;

use crate::error::{DownloadError, Result};
use crate::util;

const CHUNK_SIZE_MIN: u64 = 9_000_000;
const CHUNK_SIZE_MAX: u64 = 10_000_000;

/// A stream and the file it is stored in
pub(crate) struct StreamDownload {
    pub(crate) file: PathBuf,
    pub(crate) url: String,
}

/// What all requests of one download share
pub(crate) struct Transfer<'a> {
    pub(crate) http: &'a Client,
    pub(crate) user_agent: &'a str,
    #[cfg(feature = "indicatif")]
    pub(crate) progress: Option<&'a ProgressBar>,
}

impl Transfer<'_> {
    pub(crate) async fn download_streams(&self, downloads: &[StreamDownload]) -> Result<()> {
        stream::iter(downloads.iter().map(Ok))
            .try_for_each_concurrent(2, |d| self.download_single_file(&d.url, &d.file))
            .await
    }

    async fn download_single_file(&self, url: &str, output_path: &Path) -> Result<()> {
        // Check if file is already downloaded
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
            let original_size = self.fetch_size(url).await?;

            match file_size.cmp(&original_size) {
                Ordering::Less => {
                    // Partially downloaded
                    size = Some(original_size);
                    offset = file_size;

                    #[cfg(feature = "indicatif")]
                    if let Some(pb) = self.progress {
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
                    return Err(DownloadError::Other(
                        format!(
                            "Already downloaded file {} is larger than original",
                            output_path_tmp.display()
                        )
                        .into(),
                    ));
                }
            }
        }

        tracing::debug!("downloading {} to {}", url, output_path.display());

        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&output_path_tmp)
            .await?;

        let gvideo_size = size.filter(|_| is_gvideo);
        let res = if let Some(size) = gvideo_size {
            self.download_chunks_by_param(&mut file, url, size, offset)
                .await
        } else {
            self.download_chunks_by_header(&mut file, url, size, offset)
                .await
        };

        drop(file);
        if let Err(e) = res {
            // Remove temporary file if nothing was downloaded (e.g. 403 error)
            if std::fs::metadata(&output_path_tmp)
                .map(|md| md.len() == 0)
                .unwrap_or_default()
            {
                // An empty file left behind is only resumed from the start
                _ = std::fs::remove_file(&output_path_tmp);
            }
            return Err(e);
        }

        fs::rename(&output_path_tmp, output_path).await?;
        Ok(())
    }

    /// Ask the server for the size of a stream
    async fn fetch_size(&self, url: &str) -> Result<u64> {
        let res = self
            .http
            .head(url)
            .header(header::USER_AGENT, self.user_agent)
            .header(header::RANGE, "bytes=0-0")
            .send()
            .await?
            .error_for_status()?;
        let (_, size) = content_range(&res)?;
        Ok(size)
    }

    /// Use the HTTP range header to download a stream in chunks.
    ///
    /// This is the standardized method that works on all web servers,
    /// but I have observed throttling using this method.
    async fn download_chunks_by_header(
        &self,
        file: &mut File,
        url: &str,
        mut size: Option<u64>,
        mut offset: u64,
    ) -> Result<()> {
        loop {
            let range = get_download_range(offset, size);
            tracing::debug!("Fetching range {}-{}", range.start, range.end);

            let res = self
                .http
                .get(url)
                .header(header::USER_AGENT, self.user_agent)
                .header(header::ORIGIN, "https://www.youtube.com")
                .header(header::REFERER, "https://www.youtube.com/")
                .header(
                    header::RANGE,
                    format!("bytes={}-{}", range.start, range.end),
                )
                .send()
                .await?
                .error_for_status()?;

            body_length(&res, &range)?;

            // Content-Range: bytes 0-100/451368980
            let (parsed_offset, parsed_size) = content_range(&res)?;

            offset = parsed_offset + 1;
            let total = match size {
                Some(size) => size,
                None => {
                    size = Some(parsed_size);
                    #[cfg(feature = "indicatif")]
                    if let Some(pb) = self.progress {
                        pb.inc_length(parsed_size);
                    }
                    parsed_size
                }
            };

            self.write_body(res, file).await?;

            if offset >= total {
                break;
            }
        }
        Ok(())
    }

    /// Use the `range` url parameter to download a stream in chunks.
    ///
    /// This is used by YouTube's web player. The file size
    /// must be known beforehand (it is included in the stream url).
    async fn download_chunks_by_param(
        &self,
        file: &mut File,
        url: &str,
        size: u64,
        mut offset: u64,
    ) -> Result<()> {
        #[cfg(feature = "indicatif")]
        if let Some(pb) = self.progress {
            pb.inc_length(size);
        }

        loop {
            let range = get_download_range(offset, Some(size));
            tracing::debug!("Fetching range {}-{}", range.start, range.end);

            let chunk_url =
                Url::parse_with_params(url, [("range", format!("{}-{}", range.start, range.end))])
                    .map_err(|e| DownloadError::Progressive(format!("url parsing: {e}").into()))?;

            let res = self
                .http
                .get(chunk_url)
                .header(header::USER_AGENT, self.user_agent)
                .header(header::ORIGIN, "https://www.youtube.com")
                .header(header::REFERER, "https://www.youtube.com/")
                .send()
                .await?
                .error_for_status()?;

            let length = body_length(&res, &range)?;
            self.write_body(res, file).await?;

            offset += length;
            tracing::debug!("offset inc by {}, new: {}", length, offset);
            if offset >= size {
                break;
            }
        }
        Ok(())
    }

    /// Append the body of an answer to the file
    async fn write_body(&self, res: Response, file: &mut File) -> Result<()> {
        let mut stream = res.bytes_stream();
        while let Some(item) = stream.next().await {
            let mut chunk = item?;
            #[cfg(feature = "indicatif")]
            if let Some(pb) = self.progress {
                pb.inc(chunk.len() as u64);
            }
            file.write_all_buf(&mut chunk).await?;
        }
        Ok(())
    }
}

/// Get the first and the last byte of the next chunk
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

/// Length of the answer to a range request, an error if it is empty
fn body_length(res: &Response, range: &Range<u64>) -> Result<u64> {
    match res.content_length() {
        Some(length) if length > 0 => Ok(length),
        _ => Err(DownloadError::Progressive(
            format!("empty chunk {}-{}", range.start, range.end).into(),
        )),
    }
}

fn content_range(res: &Response) -> Result<(u64, u64)> {
    let value = res
        .headers()
        .get(header::CONTENT_RANGE)
        .ok_or(DownloadError::Progressive(
            "Did not get Content-Range header".into(),
        ))?
        .to_str()
        .map_err(|_| {
            DownloadError::Progressive("could not convert Content-Range header to string".into())
        })?;
    parse_cr_header(value)
}

/// Parse a Content-Range header into the last byte and the total size
fn parse_cr_header(cr_header: &str) -> Result<(u64, u64)> {
    static PATTERN: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"bytes (\d+)-(\d+)/(\d+)").expect("the pattern is a valid constant")
    });

    let captures = PATTERN.captures(cr_header).ok_or_else(|| {
        DownloadError::Progressive(
            format!("Content-Range header '{cr_header}' does not match pattern").into(),
        )
    })?;
    let number = |group: usize| {
        captures[group]
            .parse::<u64>()
            .map_err(|_| DownloadError::Progressive("could not parse range header number".into()))
    };

    Ok((number(2)?, number(3)?))
}
