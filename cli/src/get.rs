//! The `get` command

use owo_colors::OwoColorize;
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::richtext::ToPlaintext;
use rustypipe::model::traits::YtEntity;
use rustypipe::model::{TrackType, UrlTarget};
use rustypipe::param::ChannelVideoTab;

use crate::args::{ChannelTab, CommentsOrder, GetArgs};
use crate::output::terminal;
use crate::output::{
    number_or_unknown, print_artists, print_comments, print_data, print_description,
    print_duration, print_entities, print_h2, print_richtext, print_tracks, print_verification,
};

pub async fn run(rp: &RustyPipe, args: &GetArgs) -> anyhow::Result<()> {
    if let Some(ctoken) = args.id.strip_prefix("replies:") {
        return get_replies(rp, ctoken, args).await;
    }

    let target = rp.query().resolve_string(&args.id, false).await?;

    match target {
        UrlTarget::Video { id, .. } => {
            if args.lyrics {
                get_lyrics(rp, &id, args).await
            } else if args.music {
                get_music_details(rp, &id, args).await
            } else if args.player {
                get_player(rp, &id, args).await
            } else {
                Box::pin(get_video_details(rp, &id, args)).await
            }
        }
        UrlTarget::Channel { id } => {
            if args.music {
                Box::pin(get_artist(rp, &id, args)).await
            } else if args.rss {
                get_channel_rss(rp, &id, args).await
            } else {
                match args.tab {
                    ChannelTab::Videos => {
                        get_channel_videos(rp, &id, ChannelVideoTab::Videos, args).await
                    }
                    ChannelTab::Shorts => {
                        get_channel_videos(rp, &id, ChannelVideoTab::Shorts, args).await
                    }
                    ChannelTab::Live => {
                        get_channel_videos(rp, &id, ChannelVideoTab::Live, args).await
                    }
                    ChannelTab::Playlists => get_channel_playlists(rp, &id, args).await,
                    ChannelTab::Info => get_channel_info(rp, &id, args).await,
                }
            }
        }
        UrlTarget::Playlist { id } => {
            if args.music {
                get_music_playlist(rp, &id, args).await
            } else {
                get_playlist(rp, &id, args).await
            }
        }
        UrlTarget::Album { id } => get_album(rp, &id, args).await,
    }
}

async fn get_replies(rp: &RustyPipe, ctoken: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        ..
    } = *args;
    let mut replies = rp.query().video_comments(ctoken, None).await?;
    replies.extend_limit(&rp.query(), limit).await?;
    match format {
        Some(format) => print_data(&replies.items, format, pretty)?,
        None => print_comments(&replies.items),
    }
    Ok(())
}

async fn get_lyrics(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let details = rp.query().music_details(id).await?;
    match details.lyrics_id {
        Some(lyrics_id) => {
            let lyrics = rp.query().music_lyrics(lyrics_id).await?;
            match format {
                Some(format) => print_data(&lyrics, format, pretty)?,
                None => terminal::paintln!("{}\n\n{}", lyrics.body, lyrics.footer.blue()),
            }
        }
        None => eprintln!("no lyrics found"),
    }
    Ok(())
}

async fn get_music_details(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let details = rp.query().music_details(id).await?;
    match format {
        Some(format) => print_data(&details, format, pretty)?,
        None => {
            let typ_str = match details.track.track_type {
                TrackType::Track => "[Track]",
                TrackType::Video => "[MV]",
                TrackType::Episode => "[Episode]",
            };
            terminal::paintln!("{}", typ_str.on_green().black());
            terminal::paint!(
                "{} [{}]",
                details.track.name.green().bold(),
                details.track.id
            );
            print_duration(details.track.duration);
            println!();
            print_artists(&details.track.artists);
            println!();
            if details.track.track_type.is_track() {
                terminal::paintln!(
                    "{} {}",
                    "Album:".blue(),
                    details
                        .track
                        .album
                        .as_ref()
                        .map(|b| b.id.as_str())
                        .unwrap_or("None")
                )
            }
            if let Some(view_count) = details.track.view_count {
                terminal::paintln!("{} {}", "Views:".blue(), view_count);
            }
        }
    }
    Ok(())
}

async fn get_player(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let player = match &args.client_type {
        Some(client_types) => {
            let client_types = client_types
                .iter()
                .map(|c| ClientType::from(*c))
                .collect::<Vec<_>>();
            rp.query().player_from_clients(id, &client_types).await
        }
        None => rp.query().player(id).await,
    }?;
    print_data(&player, format.unwrap_or_default(), pretty)?;
    Ok(())
}

async fn get_video_details(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        comments,
        ..
    } = *args;
    let mut details = rp.query().video_details(id).await?;

    match comments {
        Some(CommentsOrder::Top) => {
            details.top_comments.extend_limit(rp.query(), limit).await?;
        }
        Some(CommentsOrder::Latest) => {
            details
                .latest_comments
                .extend_limit(rp.query(), limit)
                .await?;
        }
        None => {}
    }

    match format {
        Some(format) => print_data(&details, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} [{}]",
                "[Video]".on_green().black(),
                details.name.green().bold(),
                details.id
            );
            terminal::paintln!(
                "{} {} [{}]",
                "Channel:".blue(),
                details.channel.name,
                details.channel.id
            );
            if let Some(subs) = details.channel.subscriber_count {
                terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
            }
            if let Some(date) = details.publish_date {
                terminal::paintln!("{} {}", "Date:".blue(), date);
            }
            terminal::paintln!("{} {}", "Views:".blue(), details.view_count);
            if let Some(likes) = details.like_count {
                terminal::paintln!("{} {}", "Likes:".blue(), likes);
            }
            if let Some(comments) = details.top_comments.count {
                terminal::paintln!("{} {}", "Comments:".blue(), comments);
            }
            if details.is_ccommons {
                terminal::paintln!("{}", "Creative Commons".green());
            }
            if details.is_live {
                terminal::paintln!("{}", "Livestream".red());
            }
            print_richtext(&details.description);
            if !details.recommended.is_empty() {
                print_h2("Recommended");
                print_entities(&details.recommended.items, false);
            }
            let comment_list = comments.map(|c| match c {
                CommentsOrder::Top => &details.top_comments.items,
                CommentsOrder::Latest => &details.latest_comments.items,
            });
            if let Some(comment_list) = comment_list {
                print_comments(comment_list)
            }
        }
    }
    Ok(())
}

async fn get_artist(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let artist = rp.query().music_artist(id, true).await?;
    match format {
        Some(format) => print_data(&artist, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} [{}]",
                "[Artist]".on_green().black(),
                artist.name.green().bold(),
                artist.id
            );
            if let Some(subs) = artist.subscriber_count {
                terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
            }
            if let Some(url) = artist.wikipedia_url {
                terminal::paintln!("{} {}", "Wikipedia:".blue(), url);
            }
            if let Some(id) = artist.tracks_playlist_id {
                terminal::paintln!("{} {}", "All tracks:".blue(), id);
            }
            if let Some(id) = artist.videos_playlist_id {
                terminal::paintln!("{} {}", "All videos:".blue(), id);
            }
            if let Some(id) = artist.radio_id {
                terminal::paintln!("{} {}", "Radio:".blue(), id);
            }
            print_description(artist.description);
            if !artist.tracks.is_empty() {
                print_h2("Tracks");
                print_tracks(&artist.tracks);
            }
            if !artist.albums.is_empty() {
                print_h2("Albums");
                for b in artist.albums {
                    terminal::paint!("[{}] {} ({:?}", b.id, b.name.bold(), b.album_type);
                    if let Some(y) = b.year {
                        print!(", {y}");
                    }
                    println!(")");
                }
            }
            if !artist.playlists.is_empty() {
                print_h2("Playlists");
                print_entities(&artist.playlists, false);
            }
            if !artist.similar_artists.is_empty() {
                print_h2("Similar artists");
                print_entities(&artist.similar_artists, false);
            }
        }
    }
    Ok(())
}

async fn get_channel_rss(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let rss = rp.query().channel_rss(id).await?;

    match format {
        Some(format) => print_data(&rss, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} [{}]\n{} {}",
                "[Channel RSS]".on_green().black(),
                rss.name.green().bold(),
                rss.id,
                "Created on:".blue(),
                rss.create_date,
            );
            if let Some(v) = rss.videos.first() {
                terminal::paintln!("{} {} [{}]", "Latest video:".blue(), v.publish_date, v.id);
            }
            println!();
            print_entities(&rss.videos, false);
        }
    }
    Ok(())
}

async fn get_channel_videos(
    rp: &RustyPipe,
    id: &str,
    video_tab: ChannelVideoTab,
    args: &GetArgs,
) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        tab,
        ..
    } = *args;
    let mut channel = rp.query().channel_videos_tab(id, video_tab).await?;

    channel.content.extend_limit(rp.query(), limit).await?;

    match format {
        Some(format) => print_data(&channel, format, pretty)?,
        None => {
            terminal::paint!(
                "{}\n{} {} [{}]",
                format!("[Channel {tab:?}]").on_green().black(),
                channel.name.green().bold(),
                channel.handle.unwrap_or_default(),
                channel.id
            );
            print_verification(channel.verification);
            println!();
            if let Some(subs) = channel.subscriber_count {
                terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
            }
            if let Some(vids) = channel.video_count {
                terminal::paintln!("{} {}", "Videos:".blue(), vids);
            }
            print_description(Some(channel.description));
            println!();
            print_entities(&channel.content.items, false);
        }
    }
    Ok(())
}

async fn get_channel_playlists(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        tab,
        ..
    } = *args;
    let mut channel = rp.query().channel_playlists(id).await?;
    channel.content.extend_limit(rp.query(), limit).await?;

    match format {
        Some(format) => print_data(&channel, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} {} [{}]",
                format!("[Channel {tab:?}]").on_green().black(),
                channel.name.green().bold(),
                channel.handle.unwrap_or_default(),
                channel.id
            );
            print_description(Some(channel.description));
            if let Some(subs) = channel.subscriber_count {
                terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
            }
            if let Some(vids) = channel.video_count {
                terminal::paintln!("{} {}", "Videos:".blue(), vids);
            }
            println!();
            print_entities(&channel.content.items, false);
        }
    }
    Ok(())
}

async fn get_channel_info(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let info = rp.query().channel_info(id).await?;

    match format {
        Some(format) => print_data(&info, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} {}",
                "[Channel info]".on_green().black(),
                "ID:".blue(),
                info.id
            );
            print_description(Some(info.description));
            if let Some(subs) = info.subscriber_count {
                terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
            }
            if let Some(vids) = info.video_count {
                terminal::paintln!("{} {}", "Videos:".blue(), vids);
            }
            if let Some(views) = info.view_count {
                terminal::paintln!("{} {}", "Views:".blue(), views);
            }
            if let Some(created) = info.create_date {
                terminal::paintln!("{} {}", "Created on:".blue(), created);
            }
            if let Some(country) = info.country {
                terminal::paintln!("{} {}", "Country:".blue(), country);
            }
            if !info.links.is_empty() {
                print_h2("Links");
                for (name, url) in &info.links {
                    terminal::paintln!("{} {}", name.blue(), url);
                }
            }
        }
    }
    Ok(())
}

async fn get_music_playlist(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        ..
    } = *args;
    let mut playlist = rp.query().music_playlist(id).await?;
    playlist.tracks.extend_limit(rp.query(), limit).await?;
    match format {
        Some(format) => print_data(&playlist, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} [{}]\n{} {}",
                "[MusicPlaylist]".on_green().black(),
                playlist.name.green().bold(),
                playlist.id,
                "Tracks:".blue(),
                number_or_unknown(playlist.track_count),
            );
            if let Some(n) = playlist.channel_name() {
                terminal::paint!("{} {}", "Author:".blue(), n.bold());
                if let Some(id) = playlist.channel_id() {
                    terminal::paint!(" [{id}]");
                }
                println!();
            }
            print_description(playlist.description.map(|d| d.to_plaintext()));
            println!();
            print_tracks(&playlist.tracks.items);
        }
    }
    Ok(())
}

async fn get_playlist(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs {
        format,
        pretty,
        limit,
        ..
    } = *args;
    let mut playlist = rp.query().playlist(id).await?;
    playlist.videos.extend_limit(rp.query(), limit).await?;
    match format {
        Some(format) => print_data(&playlist, format, pretty)?,
        None => {
            terminal::paintln!(
                "{}\n{} [{}]\n{} {}",
                "[Playlist]".on_green().black(),
                playlist.name.green().bold(),
                playlist.id,
                "Videos:".blue(),
                playlist.video_count,
            );
            if let Some(n) = playlist.channel_name() {
                terminal::paint!("{} {}", "Author:".blue(), n.bold());
                if let Some(id) = playlist.channel_id() {
                    terminal::paint!(" [{id}]");
                }
                println!();
            }
            if let Some(last_update) = playlist.last_update {
                terminal::paintln!("{} {}", "Last update:".blue(), last_update);
            }
            print_description(playlist.description.map(|d| d.to_plaintext()));
            println!();
            print_entities(&playlist.videos.items, false);
        }
    }
    Ok(())
}

async fn get_album(rp: &RustyPipe, id: &str, args: &GetArgs) -> anyhow::Result<()> {
    let GetArgs { format, pretty, .. } = *args;
    let album = rp.query().music_album(id).await?;
    match format {
        Some(format) => print_data(&album, format, pretty)?,
        None => {
            terminal::paint!(
                "{}\n{} [{}] ({:?}",
                "[Album]".on_green().black(),
                album.name.green().bold(),
                album.id,
                album.album_type
            );
            if let Some(year) = album.year {
                print!(", {year}");
            }
            println!(")");
            if album.artists.is_empty() {
                // "Various Artists"
                if let Some(n) = album.channel_name() {
                    terminal::paintln!("{} {}", "Artist:".blue(), n);
                }
            } else {
                terminal::paint!("{} ", "Artist:".blue());
                print_artists(&album.artists);
                println!();
            }
            print_description(album.description.map(|d| d.to_plaintext()));
            println!();
            print_tracks(&album.tracks);
            if !album.variants.is_empty() {
                print_h2("Variants");
                print_entities(&album.variants, false);
            }
        }
    }
    Ok(())
}
