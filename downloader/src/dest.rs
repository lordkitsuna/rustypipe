//! Download destinations and the file names built from video metadata

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::{Component, PathBuf};

use once_cell::sync::Lazy;
use regex::{Captures, Regex};

use crate::video::DownloadVideo;

/// Longest file name in bytes. File systems allow 255, the rest is for the extensions of
/// the finished and the temporary files.
const FILE_NAME_LIMIT: usize = 200;

/// Where a download is stored
#[derive(Clone)]
pub(crate) enum DownloadDest {
    Default,
    File(PathBuf),
    Dir(PathBuf),
    Template(PathBuf),
}

impl DownloadDest {
    /// Path of the finished file
    pub(crate) fn output_path(&self, v: &DownloadVideo, extension: &str) -> PathBuf {
        let path = self.get_dest_path(v);
        if matches!(self, DownloadDest::File(_)) {
            return path.with_extension(extension);
        }
        // Append: a dot in a video title does not start an extension
        let mut path = path.into_os_string();
        path.push(".");
        path.push(extension);
        path.into()
    }

    /// Path given by the user, or built from the metadata without an extension
    fn get_dest_path(&self, v: &DownloadVideo) -> PathBuf {
        match self {
            DownloadDest::Default => PathBuf::from(video_filename(v)),
            DownloadDest::File(p) => p.clone(),
            DownloadDest::Dir(p) => p.join(video_filename(v)),
            DownloadDest::Template(t) => {
                let has_extension = t.extension().and_then(OsStr::to_str).is_some_and(|ext| {
                    !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                });
                let without_extension = if has_extension {
                    t.with_extension("")
                } else {
                    t.clone()
                };
                without_extension
                    .components()
                    .map(|component| match component {
                        Component::Normal(part) => {
                            PathBuf::from(render_template_part(&part.to_string_lossy(), v))
                        }
                        // `/`, `.` and `..` written by the user, never part of the metadata
                        other => PathBuf::from(other.as_os_str()),
                    })
                    .collect()
            }
        }
    }
}

fn video_filename(v: &DownloadVideo) -> String {
    render_template_part("{track} {title} [{id}]", v)
}

/// Build a file name from one path component of a template
fn render_template_part(part: &str, v: &DownloadVideo) -> String {
    let title = v.name.as_deref();
    let mut name = filenamify::filenamify(&fill_variables(part, v, title));

    // Shorten the title first: the ID, which usually follows it, tells the files apart
    let excess = name.len().saturating_sub(FILE_NAME_LIMIT);
    if let Some(title) = title.filter(|_| excess > 0) {
        let title = shorten(title, title.len().saturating_sub(excess)).trim_end();
        name = filenamify::filenamify(&fill_variables(part, v, Some(title)));
    }

    match shorten(&name, FILE_NAME_LIMIT).trim() {
        "" | "." | ".." => "-".to_owned(),
        name => name.to_owned(),
    }
}

/// Replace the variables in a template
///
/// The spaces after a variable without a value are removed with it.
fn fill_variables(part: &str, v: &DownloadVideo, title: Option<&str>) -> String {
    static VARIABLE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"\{(\w+)\}( *)").expect("the pattern is a valid constant"));

    let filled = VARIABLE.replace_all(part, |captures: &Captures| {
        let value: Option<Cow<str>> = match &captures[1] {
            "id" => Some(Cow::from(&v.id)),
            "title" => title.map(Cow::from),
            "channel" => v.channel_name.as_deref().map(Cow::from),
            "channel_id" | "channelId" => v.channel_id.as_deref().map(Cow::from),
            "album" => v.album_name.as_deref().map(Cow::from),
            "album_id" | "albumId" => v.album_id.as_deref().map(Cow::from),
            "track" => v.track_nr.map(|n| Cow::from(format!("{n:02}"))),
            _ => None,
        };
        match value {
            Some(value) => format!("{value}{}", &captures[2]),
            None => String::new(),
        }
    });
    filled.trim().to_owned()
}

/// Cut a text to at most `limit` bytes without splitting a character
fn shorten(text: &str, limit: usize) -> &str {
    let end = text
        .char_indices()
        .map(|(start, c)| start + c.len_utf8())
        .take_while(|end| *end <= limit)
        .last()
        .unwrap_or_default();
    text.get(..end).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn template() {
        let dest =
            DownloadDest::Template(PathBuf::from("{channel}/{album}/{track} {title} [{id}]"));
        let track_path = dest.get_dest_path(&DownloadVideo {
            id: "a3Fo1vYyiDw".to_owned(),
            name: Some("Volle Kraft voraus".to_owned()),
            channel_id: Some("UCE7_p3lcXA-YXRZp2PjrgYw".to_owned()),
            channel_name: Some("Helene Fischer".to_owned()),
            album_id: Some("MPREb_O2gXCdCVGsZ".to_owned()),
            album_name: Some("Rausch (Deluxe)".to_owned()),
            track_nr: Some(1),
        });
        assert_eq!(
            track_path.to_str().unwrap(),
            "Helene Fischer/Rausch (Deluxe)/01 Volle Kraft voraus [a3Fo1vYyiDw]"
        );

        let video_path = dest.get_dest_path(&DownloadVideo {
            id: "5en96GIijXk".to_owned(),
            name: Some("a pretty cloud, and a happy duck".to_owned()),
            channel_id: Some("UCl2mFZoRqjw_ELax4Yisf6w".to_owned()),
            channel_name: Some("Louis Rossmann".to_owned()),
            album_id: None,
            album_name: None,
            track_nr: None,
        });
        assert_eq!(
            video_path.to_str().unwrap(),
            "Louis Rossmann/-/a pretty cloud, and a happy duck [5en96GIijXk]"
        );

        let ido_path = dest.get_dest_path(&DownloadVideo {
            id: "5en96GIijXk".to_owned(),
            name: None,
            channel_id: None,
            channel_name: None,
            album_id: None,
            album_name: None,
            track_nr: None,
        });
        assert_eq!(ido_path.to_str().unwrap(), "-/-/[5en96GIijXk]");
    }

    fn video(title: &str) -> DownloadVideo {
        DownloadVideo {
            id: "5en96GIijXk".to_owned(),
            name: Some(title.to_owned()),
            channel_id: Some("UCl2mFZoRqjw_ELax4Yisf6w".to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn dots_in_titles() {
        let first = video("Song (feat. A)");
        let dir = DownloadDest::Dir(PathBuf::from("music"));
        assert_eq!(
            dir.output_path(&first, "opus"),
            PathBuf::from("music/Song (feat. A) [5en96GIijXk].opus")
        );

        // An extension in the template or file is replaced
        let template = DownloadDest::Template(PathBuf::from("{title}.mp4"));
        assert_eq!(
            template.output_path(&first, "opus"),
            PathBuf::from("Song (feat. A).opus")
        );
        let file = DownloadDest::File(PathBuf::from("song.mp4"));
        assert_eq!(file.output_path(&first, "opus"), PathBuf::from("song.opus"));
    }

    #[test]
    fn long_title_keeps_id() {
        let name = video_filename(&video(&"猫".repeat(100)));
        assert!(name.len() <= FILE_NAME_LIMIT, "{} bytes", name.len());
        assert!(name.ends_with("猫 [5en96GIijXk]"), "got {name}");
    }

    #[test]
    fn title_stays_one_component() {
        let dir = DownloadDest::Dir(PathBuf::from("music"));
        let path = dir.output_path(&video("../../a/b\\c"), "mp4");
        assert_eq!(path.parent(), Some(Path::new("music")));

        let template = DownloadDest::Template(PathBuf::from("music/{title}/{id}"));
        let path = template.output_path(&video(".."), "mp4");
        assert_eq!(path.components().count(), 3, "got {}", path.display());
        assert!(
            path.components().all(|c| c != Component::ParentDir),
            "got {}",
            path.display()
        );
    }

    #[test]
    fn template_root_and_ids() {
        let template = DownloadDest::Template(PathBuf::from("/music/{channel_id}/{id}"));
        assert_eq!(
            template.output_path(&video("a"), "mp4"),
            PathBuf::from("/music/UCl2mFZoRqjw_ELax4Yisf6w/5en96GIijXk.mp4")
        );
        let template = DownloadDest::Template(PathBuf::from("../{channelId}"));
        assert_eq!(
            template.output_path(&video("a"), "mp4"),
            PathBuf::from("../UCl2mFZoRqjw_ELax4Yisf6w.mp4")
        );
    }
}
