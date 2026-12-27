//! # Error reporting
//!
//! Due to the instability of the Innertube API, RustyPipe may not be able to parse
//! every item from every YouTube response. To allow for easy debugging, RustyPipe
//! can create and store error reports.
//!
//! These reports contain information about the RustyPipe client, the performed
//! operation, the request sent to YouTube and the received response data.
//!
//! With the report data the error can be reproduced and RustyPipe can be patched to
//! handle YouTube's changes to the response model.
//!
//! By default, RustyPipe stores the reports as JSON files
//! (e.g `rustypipe_reports/2022-11-05_22-58-59_ERR.json`).
//!
//! By implementing the [`Reporter`] trait you can handle error reports in other ways
//! (e.g. store them in a database, send them via mail, log to Sentry, etc).

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Error, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use time::macros::format_description;
use time::OffsetDateTime;
use tracing::error;

use crate::deobfuscate::DeobfData;
use crate::param::Language;
use crate::util;

pub(crate) const DEFAULT_REPORT_DIR: &str = "rustypipe_reports";

/// Once a folder has this many files or bytes, [`FileReporter`] adds no more
const MAX_REPORT_FILES: usize = 1000;
const MAX_REPORT_BYTES: u64 = 512 * 1024 * 1024;

const FILENAME_FORMAT: &[time::format_description::FormatItem] =
    format_description!("[year]-[month]-[day]_[hour]-[minute]-[second]");

/// RustyPipe error report
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Report<'a> {
    /// Information about the RustyPipe client
    pub info: RustyPipeInfo<'a>,
    /// Severity of the report
    pub level: Level,
    /// RustyPipe operation (e.g. `get_player`)
    pub operation: &'a str,
    /// Error (if occurred)
    pub error: Option<String>,
    /// Detailed error/warning messages
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub msgs: Vec<String>,
    /// Deobfuscation data (only for player requests)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deobf_data: Option<DeobfData>,
    /// HTTP request data
    pub http_request: HTTPRequest<'a>,
}

/// Information about the RustyPipe client
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RustyPipeInfo<'a> {
    /// Rust package name (`rustypipe`)
    pub package: &'a str,
    /// Package version (`0.1.0`)
    pub version: &'a str,
    /// Date/Time when the event occurred
    #[serde(with = "time::serde::rfc3339")]
    pub date: OffsetDateTime,
    /// YouTube content language
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// RustyPipe Botguard version (`rustypipe-botguard 0.1.1`)
    pub botguard_version: Option<&'a str>,
}

/// Reported HTTP request data
///
/// **Secret:** the headers and bodies carry visitor data, PO tokens and signed
/// URLs. The `Debug` output shows only their sizes.
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HTTPRequest<'a> {
    /// Request URL
    pub url: &'a str,
    /// HTTP method
    pub method: &'a str,
    /// HTTP request header
    #[serde(skip_serializing_if = "Option::is_none")]
    pub req_header: Option<BTreeMap<&'a str, String>>,
    /// HTTP request body
    #[serde(skip_serializing_if = "Option::is_none")]
    pub req_body: Option<String>,
    /// HTTP response status code
    pub status: u16,
    /// HTTP response body
    pub resp_body: String,
}

impl fmt::Debug for HTTPRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HTTPRequest")
            .field("url", &self.url)
            .field("method", &self.method)
            .field("req_headers", &self.req_header.as_ref().map(BTreeMap::len))
            .field("req_body_bytes", &self.req_body.as_ref().map(String::len))
            .field("status", &self.status)
            .field("resp_body_bytes", &self.resp_body.len())
            .finish()
    }
}

/// Severity of the report
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// **Debug**: Operation successful, or YouTube refused it (e.g. for a private video,
    /// see [`Report::error`]). Report generation was forced with
    /// [`RustyPipeQuery::report`](crate::client::RustyPipeQuery::report)
    DBG,
    /// **Warning**: Operation successful, but some parts could not be deserialized
    WRN,
    /// **Error**: Operation failed because of an HTTP error or an unreadable answer
    ERR,
}

impl<'a> RustyPipeInfo<'a> {
    pub(crate) fn new(language: Option<Language>, botguard_version: Option<&'a str>) -> Self {
        Self {
            package: env!("CARGO_PKG_NAME"),
            version: crate::VERSION,
            date: util::now_sec(),
            language,
            botguard_version,
        }
    }
}

/// Trait used to abstract the report storage behavior, so you can handle RustyPipe's
/// error reports in your preferred way.
pub trait Reporter: Sync + Send {
    /// Store a RustyPipe error report
    fn report(&self, report: &Report);
}

/// [`Reporter`] implementation that writes reports as JSON files to the given folder
///
/// On Unix, only the user running RustyPipe can read the files.
///
/// It deletes nothing: a folder with 1000 files or 512 MiB gets no more reports until
/// some are removed.
pub struct FileReporter {
    path: PathBuf,
}

impl FileReporter {
    /// Create a new reporter that stores error reports in the given folder
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    fn _report(&self, report: &Report) -> Result<(), String> {
        if is_full(&self.path, MAX_REPORT_FILES, MAX_REPORT_BYTES) {
            return Err(format!(
                "{} is full, delete old reports to get new ones",
                self.path.display()
            ));
        }
        let (file, report_path) =
            create_report_file(&self.path, report, "json").map_err(|e| e.to_string())?;
        write_report(file, report).map_err(|e| e.to_string())?;
        tracing::warn!(
            "created report: {}",
            report_path.to_str().unwrap_or_default()
        );
        Ok(())
    }
}

impl Default for FileReporter {
    fn default() -> Self {
        Self {
            path: Path::new(DEFAULT_REPORT_DIR).to_path_buf(),
        }
    }
}

impl Reporter for FileReporter {
    fn report(&self, report: &Report) {
        self._report(report)
            .unwrap_or_else(|e| error!("Could not store report file. Err: {}", e));
    }
}

/// Write the report as JSON, in large pieces: the serializer makes one write per
/// escaped character, and an answer may have millions of them
fn write_report(output: impl Write, report: &Report) -> Result<(), Error> {
    let mut output = BufWriter::new(output);
    serde_json::to_writer_pretty(&mut output, report)?;
    output.flush()
}

/// Whether the folder has at least so many files or bytes
fn is_full(root: &Path, max_files: usize, max_bytes: u64) -> bool {
    // A folder that does not exist yet is empty
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    let (mut files, mut bytes) = (0, 0);
    for metadata in entries.flatten().filter_map(|entry| entry.metadata().ok()) {
        files += 1;
        bytes += metadata.len();
    }
    files >= max_files || bytes >= max_bytes
}

/// Create a new file for `report` in the `root` folder, with a name no other
/// report has
fn create_report_file(root: &Path, report: &Report, ext: &str) -> Result<(File, PathBuf), Error> {
    fs::create_dir_all(root)?;

    let filename_prefix = format!(
        "{}_{:?}",
        report.info.date.format(FILENAME_FORMAT).unwrap_or_default(),
        report.level
    );

    let mut options = OpenOptions::new();
    // Fails if the file exists, so that reports made at the same time do not
    // overwrite each other
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut report_path = root.join(format!("{filename_prefix}.{ext}"));
    for i in 1..u32::MAX {
        match options.open(&report_path) {
            Ok(file) => return Ok((file, report_path)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                report_path = root.join(format!("{filename_prefix}_{i}.{ext}"));
            }
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use super::*;

    fn report() -> Report<'static> {
        Report {
            info: RustyPipeInfo::new(None, None),
            level: Level::ERR,
            operation: "test",
            error: None,
            msgs: Vec::new(),
            deobf_data: None,
            http_request: HTTPRequest {
                url: "https://www.youtube.com/youtubei/v1/player",
                method: "POST",
                req_header: Some(BTreeMap::from([("x-goog-visitor-id", "SECRET".to_owned())])),
                req_body: Some("SECRET".to_owned()),
                status: 200,
                resp_body: "SECRET".to_owned(),
            },
        }
    }

    #[test]
    fn reports_of_the_same_second_get_their_own_private_files() {
        let root = env::temp_dir().join(format!("rustypipe-test-reports-{}", process::id()));
        let report = report();
        let (_, first) = create_report_file(&root, &report, "json").unwrap();
        let (_, second) = create_report_file(&root, &report, "json").unwrap();
        assert_ne!(first, second, "each report has its own file");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&first).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner can read a report");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    /// Counts the writes, each of which would be a system call for a file
    struct CountingWriter {
        writes: usize,
        bytes: usize,
    }

    impl Write for CountingWriter {
        fn write(&mut self, data: &[u8]) -> Result<usize, Error> {
            self.writes += 1;
            self.bytes += data.len();
            Ok(data.len())
        }

        fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn a_report_is_written_in_large_pieces() {
        let mut report = report();
        report.http_request.resp_body = "\"".repeat(100_000);
        let mut output = CountingWriter {
            writes: 0,
            bytes: 0,
        };
        write_report(&mut output, &report).unwrap();
        assert!(output.bytes > 200_000, "{} bytes", output.bytes);
        assert!(output.writes < 1000, "{} writes", output.writes);
    }

    #[test]
    fn a_full_folder_is_noticed() {
        let root = env::temp_dir().join(format!("rustypipe-test-full-{}", process::id()));
        assert!(!is_full(&root, 1, 1), "a missing folder is empty");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("1.json"), "12345").unwrap();
        assert!(!is_full(&root, 2, 6));
        assert!(is_full(&root, 1, 6), "number of files");
        assert!(is_full(&root, 2, 5), "bytes");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn debug_output_has_no_request_data() {
        let shown = format!("{:?}", report());
        assert!(!shown.contains("SECRET"), "request data in `{shown}`");
    }
}
