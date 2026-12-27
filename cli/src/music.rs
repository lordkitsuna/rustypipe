//! The commands for YouTube Music's releases and charts

use std::str::FromStr;

use rustypipe::client::RustyPipe;
use rustypipe::param::Country;

use crate::args::Format;
use crate::output::{
    fmt_print_entities, fmt_print_tracks, print_data, print_entities, print_h1, print_h2,
    print_tracks,
};

pub async fn releases(
    rp: &RustyPipe,
    videos: bool,
    format: Option<Format>,
    pretty: bool,
) -> anyhow::Result<()> {
    if videos {
        let releases = rp.query().music_new_videos().await?;
        fmt_print_tracks(&releases, format, pretty, "New music videos")?;
    } else {
        let releases = rp.query().music_new_albums().await?;
        fmt_print_entities(&releases, format, pretty, "New albums")?;
    }
    Ok(())
}

pub async fn charts(
    rp: &RustyPipe,
    country: Option<String>,
    format: Option<Format>,
    pretty: bool,
) -> anyhow::Result<()> {
    let country = match country {
        Some(c) => Some(Country::from_str(&c)?),
        None => None,
    };
    let charts = rp.query().music_charts(country).await?;
    match format {
        Some(format) => print_data(&charts, format, pretty)?,
        None => {
            print_h1("Music charts");
            if let Some(plid) = &charts.top_playlist_id {
                print_h2(&format!("Top tracks [{plid}]"));
            } else {
                print_h2("Top tracks");
            }
            print_tracks(&charts.top_tracks);
            if let Some(plid) = &charts.trending_playlist_id {
                print_h2(&format!("Trending [{plid}]"));
            } else {
                print_h2("Trending");
            }
            print_tracks(&charts.trending_tracks);
            print_h2("Artists");
            print_entities(&charts.artists, false);

            if !charts.playlists.is_empty() {
                print_h2("Playlists");
                print_entities(&charts.playlists, false);
            }
        }
    }
    Ok(())
}
