use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

use path_macro::path;
use rstest::{fixture, rstest};
use rustypipe::client::RustyPipe;
use rustypipe::model::AudioCodec;
use rustypipe::param::StreamFilter;
use rustypipe_downloader::Downloader;
use temp_testdir::TempDir;

/// Get a new RustyPipe instance
#[fixture]
fn rp() -> RustyPipe {
    let vdata = std::env::var("YT_VDATA").ok();
    RustyPipe::builder()
        .strict()
        .storage_dir(path!(env!("CARGO_MANIFEST_DIR") / ".."))
        .visitor_data_opt(vdata)
        .build()
        .expect("the RustyPipe client can be built")
}

#[rstest]
#[tokio::test]
#[ignore = "talks to YouTube"]
async fn download_video(rp: RustyPipe) {
    let td = TempDir::default();
    let td_path = td.to_path_buf();

    let dl = Downloader::builder().rustypipe(&rp).build();

    let res = dl
        .id("UXqq0ZvbOnk")
        .to_dir(&td_path)
        .stream_filter(StreamFilter::new().video_max_res(480))
        .download()
        .await
        .unwrap();

    assert_eq!(
        res.dest,
        path!(td_path / "CHARGE - Blender Open Movie [UXqq0ZvbOnk].mp4")
    );
    assert_eq!(res.player_data.details.id, "UXqq0ZvbOnk");
}

#[rstest]
#[tokio::test]
#[ignore = "talks to YouTube"]
async fn download_music(rp: RustyPipe) {
    let td = TempDir::default();
    let td_path = td.to_path_buf();

    let dl = Downloader::builder().rustypipe(&rp);
    #[cfg(feature = "audiotag")]
    let dl = dl.audio_tag().crop_cover();
    let dl = dl.build();

    let res = dl
        .id("bVtv3st8bgc")
        .to_dir(&td_path)
        .stream_filter(
            StreamFilter::new()
                .no_video()
                .audio_codecs([AudioCodec::Opus]),
        )
        .download()
        .await
        .unwrap();

    assert_eq!(
        res.dest,
        path!(td_path / "Lord of the Riffs [bVtv3st8bgc].opus")
    );
    assert_eq!(res.player_data.details.id, "bVtv3st8bgc");
    let fm = fs::metadata(&res.dest).unwrap();
    assert_gte(fm.size(), 6_000_000, "file size");
    assert_audio_meta(
        &res.dest,
        "Lord of the Riffs",
        "Alexander Nakarada",
        "Lord of the Riffs",
        "2022-02-05",
    );
}

/// Assert that number A is greater than or equal to number B
#[track_caller]
fn assert_gte<T: PartialOrd + std::fmt::Display>(a: T, b: T, msg: &str) {
    assert!(a >= b, "expected >= {b} {msg}, got {a}");
}

#[track_caller]
fn assert_audio_meta(p: &Path, title: &str, artist: &str, album: &str, date: &str) {
    let res = Command::new("ffprobe")
        .args([
            "-loglevel",
            "error",
            "-show_entries",
            "stream_tags",
            "-of",
            "json",
        ])
        .arg(p)
        .output()
        .expect("ffprobe can be started");
    if !res.status.success() {
        panic!("ffprobe error\n{}", String::from_utf8_lossy(&res.stderr))
    }
    let res_json = serde_json::from_slice::<serde_json::Value>(&res.stdout)
        .expect("ffprobe prints JSON");
    let tags = &res_json["streams"][0]["tags"];
    assert_eq!(tags["TITLE"].as_str(), Some(title), "title tag");
    assert_eq!(tags["ARTIST"].as_str(), Some(artist), "artist tag");
    assert_eq!(tags["ALBUM"].as_str(), Some(album), "album tag");
    assert_eq!(tags["DATE"].as_str(), Some(date), "date tag");
}

/// This is just a static check to make sure all RustyPipe futures can be sent
/// between threads safely.
/// Otherwise this may cause issues when integrating RustyPipe into async projects.
#[expect(dead_code, reason = "only compiled, never run")]
async fn all_send_and_sync() {
    fn send_and_sync<T: Send + Sync>(_t: T) {}

    let dl = Downloader::default();
    let dlq = dl.id("");
    send_and_sync(dlq.download());
}
