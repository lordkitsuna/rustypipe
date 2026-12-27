//! The commands for the library of the signed-in user

use owo_colors::OwoColorize;
use rustypipe::client::RustyPipe;
use rustypipe::model::paginator::Paginator;

use crate::args::{Format, HistoryArgs, SubscriptionFormat, SubscriptionsArgs};
use crate::output::terminal;
use crate::output::{
    cut_notice, fmt_print_entities, fmt_print_subscriptions, fmt_print_tracks, print_artists, print_data,
    print_duration, print_entity,
};

/// Say that a saved list is not complete. The items are printed without the token for the next
/// page, so the output does not show it.
fn warn_if_cut<T>(list: &Paginator<T>, title: &str) {
    let n_items = list.items.len();
    if let Some(notice) = cut_notice(n_items, n_items, list.is_exhausted()) {
        tracing::warn!("{title}: {notice}");
    }
}

pub async fn history(rp: &RustyPipe, args: HistoryArgs) -> anyhow::Result<()> {
    let HistoryArgs {
        format,
        pretty,
        limit,
        music,
        search,
    } = args;
    if music {
        let mut history = rp.query().music_history().await?;
        history.extend_limit(rp.query(), limit).await?;

        match format {
            Some(format) => print_data(&history, format, pretty)?,
            None => {
                terminal::paintln!("{}", "[Music history]".on_green().black());

                let mut last_date = None;
                for item in history.items {
                    if last_date != item.playback_date {
                        println!();
                        if let Some(dt) = item.playback_date {
                            terminal::paintln!("{}", dt.green().underline());
                        }
                        last_date = item.playback_date;
                    }

                    let t = item.item;
                    terminal::paint!("[{}] {} - ", t.id, t.name.bold());
                    print_artists(&t.artists);
                    print_duration(t.duration);
                    println!();
                }
            }
        }
    } else {
        let mut history = match search {
            Some(query) => rp.query().history_search(query).await?,
            None => rp.query().history().await?,
        };
        history.extend_limit(rp.query(), limit).await?;

        match format {
            Some(format) => print_data(&history, format, pretty)?,
            None => {
                terminal::paintln!("{}", "[History]".on_green().black());

                let mut last_date = None;
                for item in history.items {
                    if last_date != item.playback_date {
                        println!();
                        if let Some(dt) = item.playback_date {
                            terminal::paintln!("{}", dt.green().underline());
                        }
                        last_date = item.playback_date;
                    }
                    print_entity(&item.item, false);
                }
            }
        }
    }
    Ok(())
}

pub async fn subscriptions(rp: &RustyPipe, args: SubscriptionsArgs) -> anyhow::Result<()> {
    let SubscriptionsArgs {
        format,
        pretty,
        limit,
        music,
        feed,
    } = args;
    if feed
        && matches!(
            format,
            Some(SubscriptionFormat::Newpipe | SubscriptionFormat::Opml)
        )
    {
        anyhow::bail!("the feed has videos, it can only be printed as json or yaml");
    }
    if music {
        let mut subscriptions = rp.query().music_saved_artists().await?;
        subscriptions.extend_limit(rp.query(), limit).await?;
        warn_if_cut(&subscriptions, "YouTube Music artists");
        fmt_print_subscriptions(
            &subscriptions.items,
            format,
            pretty,
            "YouTube Music artists",
        )?;
    } else if feed {
        let mut feed = rp.query().subscription_feed().await?;
        feed.extend_limit(rp.query(), limit).await?;
        fmt_print_entities(&feed.items, format.map(Format::from), pretty, "Feed")?;
    } else {
        let mut subscriptions = rp.query().subscriptions().await?;
        subscriptions.extend_limit(rp.query(), limit).await?;
        warn_if_cut(&subscriptions, "YouTube subscriptions");
        fmt_print_subscriptions(
            &subscriptions.items,
            format,
            pretty,
            "YouTube subscriptions",
        )?;
    }
    Ok(())
}

pub async fn playlists(
    rp: &RustyPipe,
    format: Option<Format>,
    pretty: bool,
    limit: usize,
    music: bool,
) -> anyhow::Result<()> {
    if music {
        let mut playlists = rp.query().music_saved_playlists().await?;
        playlists.extend_limit(rp.query(), limit).await?;
        warn_if_cut(&playlists, "Music playlists");
        fmt_print_entities(&playlists.items, format, pretty, "Music playlists")?;
    } else {
        let mut playlists = rp.query().saved_playlists().await?;
        playlists.extend_limit(rp.query(), limit).await?;
        warn_if_cut(&playlists, "Saved playlists");
        fmt_print_entities(&playlists.items, format, pretty, "Saved playlists")?;
    }
    Ok(())
}

pub async fn albums(
    rp: &RustyPipe,
    format: Option<Format>,
    pretty: bool,
    limit: usize,
) -> anyhow::Result<()> {
    let mut albums = rp.query().music_saved_albums().await?;
    albums.extend_limit(rp.query(), limit).await?;
    warn_if_cut(&albums, "Saved albums");
    fmt_print_entities(&albums.items, format, pretty, "Saved albums")?;
    Ok(())
}

pub async fn tracks(
    rp: &RustyPipe,
    format: Option<Format>,
    pretty: bool,
    limit: usize,
) -> anyhow::Result<()> {
    let mut tracks = rp.query().music_saved_tracks().await?;
    tracks.extend_limit(rp.query(), limit).await?;
    warn_if_cut(&tracks, "Saved tracks");
    fmt_print_tracks(&tracks.items, format, pretty, "Saved tracks")?;
    Ok(())
}
