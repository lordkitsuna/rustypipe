//! Download destinations and the file names built from video metadata

use std::borrow::Cow;
use std::path::PathBuf;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::video::DownloadVideo;

/// Where a download is stored
#[derive(Clone)]
pub(crate) enum DownloadDest {
    Default,
    File(PathBuf),
    Dir(PathBuf),
    Template(PathBuf),
}

impl DownloadDest {
    pub(crate) fn get_dest_path(&self, v: &DownloadVideo) -> PathBuf {
        static RE_TEMPLATE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\{\w+\} *"#).unwrap());

        match self {
            DownloadDest::Default => PathBuf::from(video_filename(v)),
            DownloadDest::File(p) => p.clone(),
            DownloadDest::Dir(p) => p.join(video_filename(v)),
            DownloadDest::Template(t) => t
                .iter()
                .map(|part| {
                    let s = part.to_string_lossy();

                    let (mut replaced, last_end) = RE_TEMPLATE.find_iter(&s).fold(
                        (String::new(), 0),
                        |(mut acc, last_end), m| {
                            acc += &s[last_end..m.start()];
                            let ms = m.as_str();
                            let trimmed = ms.trim_end_matches(' ');
                            let repl: Option<Cow<str>> = match trimmed.trim_matches(['{', '}']) {
                                "id" => Some(v.id.as_str().into()),
                                "title" => v.name.as_deref().map(Cow::from),
                                "channel" => v.channel_name.as_deref().map(Cow::from),
                                "channelId" => v.channel_id.as_deref().map(Cow::from),
                                "album" => v.album_name.as_deref().map(Cow::from),
                                "albumId" => v.album_id.as_deref().map(Cow::from),
                                "track" => v.track_nr.map(|n| format!("{n:02}").into()),
                                _ => None,
                            };
                            if let Some(repl) = repl {
                                acc += &repl;
                                acc += &ms[trimmed.len()..]; // preceeding whitespace
                            }
                            (acc, m.end())
                        },
                    );
                    replaced += &s[last_end..];
                    replaced = replaced.trim().to_owned();

                    if replaced.is_empty() {
                        "-".to_owned()
                    } else {
                        filenamify_lim(&replaced)
                    }
                })
                .collect(),
        }
    }
}

fn video_filename(v: &DownloadVideo) -> String {
    let mut n = format!("{} [{}]", v.name.as_deref().unwrap_or_default(), v.id);
    if let Some(track_nr) = v.track_nr {
        n = format!("{track_nr:02} {n}");
    }
    filenamify_lim(&n)
}

fn filenamify_lim(name: &str) -> String {
    let lim = 200;
    let n = filenamify::filenamify(name);

    if n.len() > lim {
        n.char_indices()
            .take_while(|(i, _)| i < &lim)
            .map(|(_, c)| c)
            .collect::<String>()
    } else {
        n
    }
}

#[cfg(test)]
mod tests {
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
}
