use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use path_macro::path;
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::YouTubeItem;
use rustypipe::param::search_filter::{self, ItemType, SearchFilter};
use rustypipe::param::{ChannelVideoTab, Country};
use rustypipe::report::{Level, Report, Reporter};

use crate::util::{self, TESTFILES_DIR};

/// Run the download functions in order and name the one that failed
macro_rules! run_steps {
    ($($step:ident),+ $(,)?) => {
        $($step().await.context(concat!("could not download ", stringify!($step)))?;)+
    };
}

/// Download the test files that do not exist yet
///
/// The files with user data come from the account whose login is stored in the working
/// directory, so they are only downloaded on request.
pub async fn download_testfiles(user_data: bool) -> Result<()> {
    run_steps![
        player,
        player_model,
        playlist,
        playlist_cont,
        video_details,
        comments_top,
        comments_latest,
        recommendations,
        channel_videos,
        channel_shorts,
        channel_livestreams,
        channel_playlists,
        channel_info,
        channel_videos_cont,
        channel_playlists_cont,
        search,
        search_cont,
        search_playlists,
        search_empty,
        trending,
        music_playlist,
        music_playlist_cont,
        music_playlist_related,
        music_album,
        music_search,
        music_search_tracks,
        music_search_albums,
        music_search_artists,
        music_search_playlists,
        music_search_cont,
        music_search_suggestion,
        music_artist,
        music_details,
        music_lyrics,
        music_related,
        music_radio,
        music_radio_cont,
        music_new_albums,
        music_new_videos,
        music_charts,
        music_genres,
        music_genre,
    ];
    if !user_data {
        return Ok(());
    }

    println!("Remove all personal data from the user data files before committing them");
    run_steps![
        history,
        subscriptions,
        subscription_feed,
        music_history,
        music_saved_artists,
        music_saved_albums,
        music_saved_tracks,
        music_saved_playlists,
    ];
    Ok(())
}

const CLIENT_TYPES: [ClientType; 5] = [
    ClientType::Desktop,
    ClientType::DesktopMusic,
    ClientType::Tv,
    ClientType::Android,
    ClientType::Ios,
];

/// [`Reporter`] that stores the response as pretty-printed JSON
pub struct TestFileReporter {
    path: PathBuf,
    /// Number of responses stored so far
    count: Mutex<u32>,
}

impl TestFileReporter {
    /// Create a reporter that writes to the given path
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            count: Mutex::new(0),
        }
    }

    /// Get the path for the next response. All but the first one get a number.
    fn next_path(&self) -> PathBuf {
        let count = {
            let mut next_count = self
                .count
                .lock()
                .expect("no panic is possible while the lock is held");
            let count = *next_count;
            *next_count += 1;
            count
        };

        let mut path = self.path.clone();
        if count > 0 {
            path.set_file_name(format!(
                "{}_{}.{}",
                path.file_stem().unwrap_or_default().to_string_lossy(),
                count,
                path.extension().unwrap_or_default().to_string_lossy()
            ));
        }
        path
    }

    fn store(&self, report: &Report) -> Result<PathBuf> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)
                .with_context(|| format!("could not create {}", dir.display()))?;
        }

        let data = serde_json::from_str::<serde_json::Value>(&report.http_request.resp_body)
            .context("the response is not JSON")?;
        let path = self.next_path();
        util::write_testfile(&path, &data)?;
        Ok(path)
    }
}

impl Reporter for TestFileReporter {
    fn report(&self, report: &Report) {
        if report.level != Level::DBG {
            println!("Error: {}", report.error.as_deref().unwrap_or_default());
            return;
        }

        match self.store(report) {
            Ok(path) => println!("Downloaded {}", path.display()),
            // A reporter cannot return an error, and the program must not end with success
            // when a test file is missing
            Err(e) => panic!("could not store {}: {e:#}", self.path.display()),
        }
    }
}

fn rp_testfile(json_path: &Path) -> Result<RustyPipe> {
    let reporter = TestFileReporter::new(json_path);
    Ok(RustyPipe::builder()
        .reporter(Box::new(reporter))
        .report()
        .strict()
        .build()?)
}

async fn player() -> Result<()> {
    let video_id = "pPvd8UxmSbQ";

    for client_type in CLIENT_TYPES {
        let json_path =
            path!(*TESTFILES_DIR / "player" / format!("{client_type:?}_video.json").to_lowercase());
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().player_from_client(video_id, client_type).await?;
    }
    Ok(())
}

async fn player_model() -> Result<()> {
    let rp = RustyPipe::builder().strict().build()?;

    for (name, id) in [("multilanguage", "tVWWp1PqDus"), ("hdr", "LXb3EKWsInQ")] {
        let json_path =
            path!(*TESTFILES_DIR / "player_model" / format!("{name}.json").to_lowercase());
        if json_path.exists() {
            continue;
        }

        let player_data = rp
            .query()
            .player_from_client(id, ClientType::Desktop)
            .await?;
        util::write_testfile(&json_path, &player_data)?;

        println!("Downloaded {}", json_path.display());
    }
    Ok(())
}

async fn playlist() -> Result<()> {
    for (name, id) in [
        ("short", "RDCLAK5uy_kFQXdnqMaQCVx2wpUM4ZfbsGCDibZtkJk"),
        ("long", "PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ"),
        ("nomusic", "PL1J-6JOckZtE_P9Xx8D3b2O6w0idhuKBe"),
        ("live", "UULVvqRdlKsE5Q8mf8YXbdIJLw"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "playlist" / format!("playlist_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().playlist(id).await?;
    }
    Ok(())
}

async fn playlist_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "playlist" / "playlist_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let playlist = rp
        .query()
        .playlist("PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ")
        .await?;

    let rp = rp_testfile(&json_path)?;
    playlist
        .videos
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn video_details() -> Result<()> {
    for (name, id) in [
        ("music", "XuM2onMGvTI"),
        ("mv", "ZeerrnuLi5E"),
        ("ccommons", "0rb9CfOvojk"),
        ("chapters", "nFDBxBUfE74"),
        ("live", "86YLFOog4GM"),
        ("agegate", "HRKu0cvrr_o"),
    ] {
        let json_path =
            path!(*TESTFILES_DIR / "video_details" / format!("video_details_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().video_details(id).await?;
    }
    Ok(())
}

async fn comments_top() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "video_details" / "comments_top.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let details = rp.query().video_details("ZeerrnuLi5E").await?;

    let rp = rp_testfile(&json_path)?;
    details
        .top_comments
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn comments_latest() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "video_details" / "comments_latest.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let details = rp.query().video_details("ZeerrnuLi5E").await?;

    let rp = rp_testfile(&json_path)?;
    details
        .latest_comments
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn recommendations() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "video_details" / "recommendations.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let details = rp.query().video_details("ZeerrnuLi5E").await?;

    let rp = rp_testfile(&json_path)?;
    details
        .recommended
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn channel_videos() -> Result<()> {
    for (name, id) in [
        ("base", "UC2DjFE7Xf11URZqWBigcVOQ"),
        ("music", "UC_vmjW5e1xEHhYjY2a0kK1A"), // YouTube Music channels have no videos
        ("shorts", "UCh8gHdtzO2tXd593_bjErWg"), // shorts and livestreams are rendered differently
        ("live", "UChs0pSaEoNLV4mevBFGaoKA"),
        ("empty", "UCxBa895m48H5idw5li7h-0g"),
        ("upcoming", "UCcvfHa-GHSOHFAjU0-Ie57A"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "channel" / format!("channel_videos_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().channel_videos(id).await?;
    }
    Ok(())
}

async fn channel_shorts() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_shorts.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .channel_videos_tab("UCh8gHdtzO2tXd593_bjErWg", ChannelVideoTab::Shorts)
        .await?;
    Ok(())
}

async fn channel_livestreams() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_livestreams.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .channel_videos_tab("UC2DjFE7Xf11URZqWBigcVOQ", ChannelVideoTab::Live)
        .await?;
    Ok(())
}

async fn channel_playlists() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_playlists.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .channel_playlists("UC2DjFE7Xf11URZqWBigcVOQ")
        .await?;
    Ok(())
}

async fn channel_info() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_info.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().channel_info("UC2DjFE7Xf11URZqWBigcVOQ").await?;
    Ok(())
}

async fn channel_videos_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_videos_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let videos = rp
        .query()
        .channel_videos("UC2DjFE7Xf11URZqWBigcVOQ")
        .await?;

    let rp = rp_testfile(&json_path)?;
    videos
        .content
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn channel_playlists_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "channel" / "channel_playlists_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let playlists = rp
        .query()
        .channel_playlists("UC2DjFE7Xf11URZqWBigcVOQ")
        .await?;

    let rp = rp_testfile(&json_path)?;
    playlists
        .content
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn search() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "search" / "default.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().search::<YouTubeItem, _>("doobydoobap").await?;
    Ok(())
}

async fn search_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "search" / "cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let search = rp.query().search::<YouTubeItem, _>("doobydoobap").await?;

    let rp = rp_testfile(&json_path)?;
    search
        .items
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn search_playlists() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "search" / "playlists.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .search_filter::<YouTubeItem, _>("pop", &SearchFilter::new().item_type(ItemType::Playlist))
        .await?;
    Ok(())
}

async fn search_empty() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "search" / "empty.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .search_filter::<YouTubeItem, _>(
            "test",
            &SearchFilter::new()
                .feature(search_filter::Feature::IsLive)
                .feature(search_filter::Feature::Is3d),
        )
        .await?;
    Ok(())
}

async fn trending() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "trends" / "trending_videos.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().trending().await?;
    Ok(())
}

async fn history() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "userdata" / "history.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().history().await?;
    Ok(())
}

async fn subscriptions() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "userdata" / "subscriptions.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().subscriptions().await?;
    Ok(())
}

async fn subscription_feed() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "userdata" / "subscription_feed.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().subscription_feed().await?;
    Ok(())
}

async fn music_playlist() -> Result<()> {
    for (name, id) in [
        ("short", "RDCLAK5uy_kFQXdnqMaQCVx2wpUM4ZfbsGCDibZtkJk"),
        ("long", "PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ"),
        ("nomusic", "PL1J-6JOckZtE_P9Xx8D3b2O6w0idhuKBe"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_playlist" / format!("playlist_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_playlist(id).await?;
    }
    Ok(())
}

async fn music_playlist_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_playlist" / "playlist_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let playlist = rp
        .query()
        .music_playlist("PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ")
        .await?;

    let rp = rp_testfile(&json_path)?;
    playlist
        .tracks
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn music_playlist_related() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_playlist" / "playlist_related.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let playlist = rp
        .query()
        .music_playlist("PL5dDx681T4bR7ZF1IuWzOv1omlRbE7PiJ")
        .await?;

    let rp = rp_testfile(&json_path)?;
    playlist
        .related_playlists
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn music_album() -> Result<()> {
    for (name, id) in [
        ("one_artist", "MPREb_nlBWQROfvjo"),
        ("various_artists", "MPREb_8QkDeEIawvX"),
        ("single", "MPREb_bHfHGoy7vuv"),
        ("description", "MPREb_PiyfuVl6aYd"),
        ("unavailable", "MPREb_AzuWg8qAVVl"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_playlist" / format!("album_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_album(id).await?;
    }
    Ok(())
}

async fn music_search() -> Result<()> {
    for (name, query) in [
        ("default", "black mamba"),
        ("typo", "liblingsmensch"),
        ("radio", "pop radio"),
        ("artist", "taylor swift"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_search" / format!("main_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_search_main(query).await?;
    }
    Ok(())
}

async fn music_search_tracks() -> Result<()> {
    for (name, query, videos) in [
        ("default", "black mamba", false),
        ("videos", "black mamba", true),
        ("typo", "liblingsmensch", false),
        (
            "no_artist_link",
            "Am sichersten seid ihr im Auto #HURRICANESWIMTEAM",
            false,
        ),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_search" / format!("tracks_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        if videos {
            rp.query().music_search_videos(query).await?;
        } else {
            rp.query().music_search_tracks(query).await?;
        }
    }
    Ok(())
}

async fn music_search_albums() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_search" / "albums.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_search_albums("black mamba").await?;
    Ok(())
}

async fn music_search_artists() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_search" / "artists.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_search_artists("black mamba").await?;
    Ok(())
}

async fn music_search_playlists() -> Result<()> {
    for (name, community) in [("ytm", false), ("community", true)] {
        let json_path = path!(*TESTFILES_DIR / "music_search" / format!("playlists_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_search_playlists("pop", community).await?;
    }
    Ok(())
}

async fn music_search_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_search" / "tracks_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let res = rp.query().music_search_tracks("black mamba").await?;

    let rp = rp_testfile(&json_path)?;
    res.items
        .next(rp.query())
        .await?
        .context("no continuation")?;
    Ok(())
}

async fn music_search_suggestion() -> Result<()> {
    for (name, query) in [("default", "t"), ("empty", "reujbhevmfndxnjrze")] {
        let json_path = path!(*TESTFILES_DIR / "music_search" / format!("suggestion_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_search_suggestion(query).await?;
    }
    Ok(())
}

async fn music_artist() -> Result<()> {
    for (name, id, all_albums) in [
        ("default", "UClmXPfaYhXOYsNn_QUyheWQ", true),
        ("only_singles", "UCfwCE5VhPMGxNPFxtVv7lRw", true),
        ("no_artist", "UCh8gHdtzO2tXd593_bjErWg", true),
        ("only_more_singles", "UC0aXrjVxG5pZr99v77wZdPQ", true),
        ("secondary_channel", "UCC9192yGQD25eBZgFZ84MPw", false),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_artist" / format!("artist_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_artist(id, all_albums).await?;
    }
    Ok(())
}

async fn music_details() -> Result<()> {
    for (name, id) in [("mv", "ZeerrnuLi5E"), ("track", "7nigXQS1Xb0")] {
        let json_path = path!(*TESTFILES_DIR / "music_details" / format!("details_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_details(id).await?;
    }
    Ok(())
}

async fn music_lyrics() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_details" / "lyrics.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let res = rp.query().music_details("n4tK7LYFxI0").await?;

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .music_lyrics(&res.lyrics_id.context("the track has no lyrics")?)
        .await?;
    Ok(())
}

async fn music_related() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_details" / "related.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let res = rp.query().music_details("ZeerrnuLi5E").await?;

    let rp = rp_testfile(&json_path)?;
    rp.query()
        .music_related(&res.related_id.context("the track has no related content")?)
        .await?;
    Ok(())
}

async fn music_radio() -> Result<()> {
    for (name, id) in [("mv", "RDAMVMZeerrnuLi5E"), ("track", "RDAMVM7nigXQS1Xb0")] {
        let json_path = path!(*TESTFILES_DIR / "music_details" / format!("radio_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_radio(id).await?;
    }
    Ok(())
}

async fn music_radio_cont() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_details" / "radio_cont.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = RustyPipe::new();
    let res = rp.query().music_radio("RDAMVM7nigXQS1Xb0").await?;

    let rp = rp_testfile(&json_path)?;
    res.next(rp.query()).await?.context("no continuation")?;
    Ok(())
}

async fn music_new_albums() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_new" / "albums_default.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_new_albums().await?;
    Ok(())
}

async fn music_new_videos() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_new" / "videos_default.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_new_videos().await?;
    Ok(())
}

async fn music_charts() -> Result<()> {
    for (name, country) in [("global", Some(Country::Zz)), ("US", Some(Country::Us))] {
        let json_path = path!(*TESTFILES_DIR / "music_charts" / format!("charts_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_charts(country).await?;
    }
    Ok(())
}

async fn music_genres() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_genres" / "genres.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_genres().await?;
    Ok(())
}

async fn music_genre() -> Result<()> {
    for (name, id) in [
        ("default", "ggMPOg1uX1lMbVZmbzl6NlJ3"),
        ("mood", "ggMPOg1uX1JOQWZFeDByc2Jm"),
    ] {
        let json_path = path!(*TESTFILES_DIR / "music_genres" / format!("genre_{name}.json"));
        if json_path.exists() {
            continue;
        }

        let rp = rp_testfile(&json_path)?;
        rp.query().music_genre(id).await?;
    }
    Ok(())
}

async fn music_history() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_userdata" / "music_history.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_history().await?;
    Ok(())
}

async fn music_saved_artists() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_userdata" / "saved_artists.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_saved_artists().await?;
    Ok(())
}

async fn music_saved_albums() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_userdata" / "saved_albums.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_saved_albums().await?;
    Ok(())
}

async fn music_saved_tracks() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_userdata" / "saved_tracks.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_saved_tracks().await?;
    Ok(())
}

async fn music_saved_playlists() -> Result<()> {
    let json_path = path!(*TESTFILES_DIR / "music_userdata" / "saved_playlists.json");
    if json_path.exists() {
        return Ok(());
    }

    let rp = rp_testfile(&json_path)?;
    rp.query().music_saved_playlists().await?;
    Ok(())
}
