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
        reject_symlink(output_path).await?;
        if output_path.exists() {
            return Ok(());
        }

        let mut extension = OsString::from(output_path.extension().unwrap_or_default());
        extension.push(".part");
        let output_path_tmp = output_path.with_extension(extension);
        reject_symlink(&output_path_tmp).await?;
        let mut offset: u64 = 0;
        let mut size: Option<u64> = None;

        // If the url is from googlevideo, extract file size from clen parameter
        let (url_base, url_params) = util::url_to_params(url)?;
        let is_gvideo = url_base
            .as_str()
            .ends_with(".googlevideo.com/videoplayback");
        if is_gvideo {
            size = url_params.get("clen").and_then(|s| s.parse::<u64>().ok());
        }

        // Check if file is partially downloaded
        let is_partial = output_path_tmp.exists();
        if is_partial {
            let file_size = output_path_tmp.metadata()?.len();
            let original_size = self.fetch_size(url).await?;

            match file_size.cmp(&original_size) {
                Ordering::Less => {
                    // Partially downloaded
                    size = Some(original_size);
                    offset = file_size;
                }
                Ordering::Equal => {
                    // Already downloaded
                    fs::rename(output_path_tmp, output_path).await?;
                    return Ok(());
                }
                Ordering::Greater => {
                    return Err(DownloadError::Other(
                        format!(
                            "Already downloaded file {} is larger than original, delete it to start again",
                            output_path_tmp.display()
                        )
                        .into(),
                    ));
                }
            }
        }

        tracing::debug!("downloading {}", output_path.display());

        #[cfg(feature = "indicatif")]
        if let (Some(pb), Some(size)) = (self.progress, size) {
            pb.inc_length(size);
            pb.inc(offset);
        }

        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            // Fails if somebody put a file or a link there since the check above
            .create_new(!is_partial)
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

        // Writes finish in the background. Wait for them, so that a failed one is noticed
        // and the file is complete before it is renamed.
        let flushed = file.flush().await;
        drop(file);
        if let Err(e) = res.and(flushed.map_err(DownloadError::from)) {
            // Remove temporary file if nothing was downloaded (e.g. 403 error)
            if fs::metadata(&output_path_tmp)
                .await
                .is_ok_and(|md| md.len() == 0)
            {
                // An empty file left behind is only resumed from the start
                _ = fs::remove_file(&output_path_tmp).await;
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
        Ok(content_range(&res)?.size)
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

            let length = body_length(&res, &range)?;
            let content = content_range(&res)?;
            offset = content.next_offset(offset, length)?;
            let total = match size {
                Some(size) => size,
                None => {
                    size = Some(content.size);
                    #[cfg(feature = "indicatif")]
                    if let Some(pb) = self.progress {
                        pb.inc_length(content.size);
                    }
                    content.size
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
            if length > size.saturating_sub(offset) {
                return Err(DownloadError::Progressive(
                    format!(
                        "chunk {}-{} has {length} bytes, more than the rest of the stream",
                        range.start, range.end
                    )
                    .into(),
                ));
            }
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

/// Fail if a temporary file is a symbolic link. The downloader makes none, so somebody else
/// who can write to the folder put it there, and it may lead to any file of this user.
async fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path).await {
        Ok(metadata) if metadata.is_symlink() => Err(DownloadError::Other(
            format!("{} is a symbolic link", path.display()).into(),
        )),
        // Other errors come up again when the file is opened
        _ => Ok(()),
    }
}

/// Get the first and the last byte of the next chunk
fn get_download_range(offset: u64, size: Option<u64>) -> Range<u64> {
    let mut rng = rand::rng();
    let chunk_size = rng.random_range(CHUNK_SIZE_MIN..CHUNK_SIZE_MAX);
    let mut chunk_end = offset.saturating_add(chunk_size);

    if let Some(size) = size {
        chunk_end = chunk_end.min(size.saturating_sub(1));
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

/// Content-Range header, e.g. `bytes 0-100/451368980`
#[derive(Debug, PartialEq, Eq)]
struct ContentRange {
    /// First byte
    start: u64,
    /// Last byte
    end: u64,
    /// Size of the whole stream
    size: u64,
}

impl ContentRange {
    /// Offset after this answer, which has to start at `offset` and have a body of
    /// `length` bytes
    fn next_offset(&self, offset: u64, length: u64) -> Result<u64> {
        match self.end.checked_add(1) {
            Some(next) if self.start == offset && next.checked_sub(offset) == Some(length) => {
                Ok(next)
            }
            _ => Err(DownloadError::Progressive(
                format!("expected {length} bytes from {offset}, got {self:?}").into(),
            )),
        }
    }
}

fn content_range(res: &Response) -> Result<ContentRange> {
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

fn parse_cr_header(cr_header: &str) -> Result<ContentRange> {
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

    Ok(ContentRange {
        start: number(1)?,
        end: number(2)?,
        size: number(3)?,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use temp_testdir::TempDir;

    use super::*;

    const STREAM: &[u8] = b"0123456789abcdefghij";

    /// Serve [`STREAM`] on a local port, always from byte 0 if `ignore_offset` is set
    fn serve(ignore_offset: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stream", listener.local_addr().unwrap());
        thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                let mut head = false;
                let mut start = 0;
                let mut end = 0;
                for line in BufReader::new(&connection).lines() {
                    let line = line.unwrap().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    head |= line.starts_with("head ");
                    if let Some(range) = line.strip_prefix("range: bytes=") {
                        let (first, last) = range.split_once('-').unwrap();
                        start = first.parse::<usize>().unwrap();
                        end = last.parse::<usize>().unwrap();
                    }
                }
                if ignore_offset {
                    start = 0;
                }
                // At most 8 bytes per answer, so that several are needed
                let end = end.min(start + 7).min(STREAM.len() - 1);
                let body = &STREAM[start..=end];
                write!(
                    connection,
                    "HTTP/1.1 206 Partial Content\r\nConnection: close\r\n\
                     Content-Length: {}\r\nContent-Range: bytes {start}-{end}/{}\r\n\r\n",
                    body.len(),
                    STREAM.len()
                )
                .unwrap();
                if !head {
                    connection.write_all(body).unwrap();
                }
            }
        });
        url
    }

    async fn download(url: &str, output: &Path) -> Result<()> {
        Transfer {
            http: &Client::new(),
            user_agent: "test",
            #[cfg(feature = "indicatif")]
            progress: None,
        }
        .download_single_file(url, output)
        .await
    }

    #[tokio::test]
    async fn resumes_partial_file() {
        let dir = TempDir::default();
        let output = dir.join("a.webm");
        std::fs::write(dir.join("a.webm.part"), &STREAM[..5]).unwrap();

        download(&serve(false), &output).await.unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), STREAM);
        assert!(!dir.join("a.webm.part").exists(), "part file is renamed");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn does_not_write_through_links() {
        let dir = TempDir::default();
        let output = dir.join("a.webm");
        let other = dir.join("other.txt");
        std::fs::write(&other, "other").unwrap();

        for link in ["a.webm.part", "a.webm"] {
            let link = dir.join(link);
            std::os::unix::fs::symlink(&other, &link).unwrap();
            download(&serve(false), &output).await.unwrap_err();
            assert_eq!(std::fs::read(&other).unwrap(), b"other");
            std::fs::remove_file(&link).unwrap();
        }
    }

    #[tokio::test]
    async fn rejects_repeated_range() {
        let dir = TempDir::default();
        let output = dir.join("a.webm");

        let error = download(&serve(true), &output).await.unwrap_err();
        assert!(
            matches!(error, DownloadError::Progressive(_)),
            "got {error}"
        );
        assert!(!output.exists(), "the broken file is not finished");
    }

    /// The server closes the connection in the middle of an answer
    #[tokio::test]
    async fn broken_connection_can_be_resumed() {
        let dir = TempDir::default();
        let output = dir.join("a.webm");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stream", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut connection, _) = listener.accept().unwrap();
            for line in BufReader::new(&connection).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let head = "HTTP/1.1 206 Partial Content\r\nContent-Length: 20\r\n\
                        Content-Range: bytes 0-19/20\r\n\r\n";
            connection.write_all(head.as_bytes()).unwrap();
            connection.write_all(&STREAM[..5]).unwrap();
        });
        let error = download(&url, &output).await.unwrap_err();
        server.join().unwrap();
        assert!(error.is_transient(), "got {error:?}");

        // What arrived is kept
        assert_eq!(
            std::fs::read(dir.join("a.webm.part")).unwrap(),
            &STREAM[..5]
        );
        download(&serve(false), &output).await.unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), STREAM);
    }

    #[test]
    fn range_limits() {
        assert_eq!(get_download_range(0, Some(0)), 0..0);
        assert_eq!(get_download_range(5, Some(10)), 5..9);
        assert_eq!(get_download_range(u64::MAX, None).end, u64::MAX);

        let content = parse_cr_header("bytes 0-18446744073709551615/20").unwrap();
        content.next_offset(0, 20).unwrap_err();
    }
}
