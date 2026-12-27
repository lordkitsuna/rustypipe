//! Joining and remuxing the downloaded streams with ffmpeg

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::fs;
use tokio::process::Command;
use tokio::time;

use crate::error::{DownloadError, Result};
use crate::transfer::StreamDownload;

/// Limit for one ffmpeg run. Streams are copied and not encoded, so even a very long video
/// on a slow disk stays far below it.
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(3600);

/// Join the downloaded streams into the output file, which is replaced if it exists
pub(crate) async fn convert_streams(
    downloads: &[StreamDownload],
    output: &Path,
    ffmpeg: &str,
    title: &str,
) -> Result<()> {
    // ffmpeg would write through a link that somebody else put there
    match fs::remove_file(output).await {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }

    let mut command = Command::new(ffmpeg);
    command
        .args(ffmpeg_args(downloads, output, title))
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let res = time::timeout(FFMPEG_TIMEOUT, command.output())
        .await
        .map_err(|_| DownloadError::Ffmpeg("timed out".into()))??;

    if !res.status.success() {
        return Err(DownloadError::Ffmpeg(
            format!("ffmpeg error: {}", String::from_utf8_lossy(&res.stderr)).into(),
        ));
    }
    Ok(())
}

fn ffmpeg_args(downloads: &[StreamDownload], output: &Path, title: &str) -> Vec<OsString> {
    // Only errors: ffmpeg's output is kept in memory
    let mut args: Vec<OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]
        .map(OsString::from)
        .to_vec();
    let mut mapping_args: Vec<OsString> = vec![];

    for (i, d) in downloads.iter().enumerate() {
        // Without a format, ffmpeg guesses it from the content. A server could then send a
        // playlist that names other files on this computer.
        if let Some(format) = d.file.extension() {
            args.push("-f".into());
            args.push(format.into());
        }
        args.push("-i".into());
        args.push(file_url(&d.file));

        mapping_args.push("-map".into());
        mapping_args.push(i.to_string().into());
    }

    args.append(&mut mapping_args);

    args.push("-c".into());
    args.push("copy".into());

    args.push("-metadata".into());
    args.push(format!("title={title}").into());

    args.push(file_url(output));
    args
}

/// Mark a path as a file, since ffmpeg takes a leading `-` for an option and `name:` for a
/// protocol
fn file_url(path: &Path) -> OsString {
    let mut url = OsString::from("file:");
    url.push(path);
    url
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    #[cfg(unix)]
    use temp_testdir::TempDir;

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn output_link_is_not_followed() {
        let dir = TempDir::default();
        let other = dir.join("other.txt");
        std::fs::write(&other, "other").unwrap();
        let output = dir.join("a.part.opus");
        std::os::unix::fs::symlink(&other, &output).unwrap();

        // `true` stands in for ffmpeg and writes nothing
        convert_streams(&[], &output, "true", "a").await.unwrap();
        assert!(
            output.symlink_metadata().is_err(),
            "the link is gone before ffmpeg writes"
        );
        assert_eq!(std::fs::read(&other).unwrap(), b"other");
    }

    #[test]
    fn title_is_no_option() {
        let downloads = [StreamDownload {
            file: PathBuf::from("-5 degrees.audio251.webm"),
            url: String::new(),
        }];
        let args = ffmpeg_args(&downloads, Path::new("-5 degrees.opus"), "-5 degrees");
        assert!(
            args.contains(&"file:-5 degrees.audio251.webm".into()),
            "got {args:?}"
        );
        assert_eq!(args.last(), Some(&"file:-5 degrees.opus".into()));
    }

    #[test]
    fn format_is_not_guessed() {
        let downloads = ["a.video137.mp4", "a.audio251.webm"].map(|file| StreamDownload {
            file: PathBuf::from(file),
            url: String::new(),
        });
        let args = ffmpeg_args(&downloads, Path::new("a.mp4"), "a");
        for expected in [
            ["-f", "mp4", "-i", "file:a.video137.mp4"],
            ["-f", "webm", "-i", "file:a.audio251.webm"],
        ] {
            assert!(
                args.windows(4).any(|args| args == expected),
                "{expected:?} is missing in {args:?}"
            );
        }
    }
}
