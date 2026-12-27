//! The `search` command

use owo_colors::OwoColorize;
use rustypipe::client::RustyPipe;
use rustypipe::model::YouTubeItem;
use rustypipe::param::search_filter::{self, SearchFilter};
use rustypipe::validate;

use crate::args::{MusicSearchCategory, SearchArgs};
use crate::output::terminal;
use crate::output::{
    print_data, print_description, print_entities, print_h1, print_music_search, print_verification,
};

pub async fn run(rp: &RustyPipe, args: SearchArgs) -> anyhow::Result<()> {
    let SearchArgs {
        query,
        format,
        pretty,
        limit,
        item_type,
        length,
        date,
        order,
        channel,
        music,
    } = args;

    match music {
        None => match channel {
            Some(channel_id) => {
                validate::channel_id(&channel_id)?;
                let mut channel = rp.query().channel_search(&channel_id, &query).await?;
                channel.content.extend_limit(rp.query(), limit).await?;

                match format {
                    Some(format) => print_data(&channel, format, pretty)?,
                    None => {
                        terminal::paint!(
                            "{}\n{} [{}]",
                            "[Channel search]".on_green().black(),
                            channel.name.green().bold(),
                            channel.id
                        );
                        print_verification(channel.verification);
                        println!();
                        if let Some(subs) = channel.subscriber_count {
                            terminal::paintln!("{} {}", "Subscribers:".blue(), subs);
                        }
                        print_description(Some(channel.description));
                        println!();
                        print_entities(&channel.content.items, false);
                    }
                }
            }
            None => {
                let filter = SearchFilter::new()
                    .item_type_opt(item_type.map(search_filter::ItemType::from))
                    .length_opt(length.map(search_filter::Length::from))
                    .date_opt(date.map(search_filter::UploadDate::from))
                    .sort_opt(order.map(search_filter::Order::from));
                let mut res = rp
                    .query()
                    .search_filter::<YouTubeItem, _>(&query, &filter)
                    .await?;
                res.items.extend_limit(rp.query(), limit).await?;

                match format {
                    Some(format) => print_data(&res, format, pretty)?,
                    None => {
                        print_h1("Search");
                        if let Some(corr) = res.corrected_query {
                            terminal::paintln!("Did you mean `{}`?", corr.magenta());
                        }
                        print_entities(&res.items.items, false);
                    }
                }
            }
        },
        Some(MusicSearchCategory::All) => {
            let res = rp.query().music_search_main(&query).await?;
            print_music_search(&res, format, pretty, true)?;
        }
        Some(MusicSearchCategory::Tracks) => {
            let mut res = rp.query().music_search_tracks(&query).await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
        Some(MusicSearchCategory::Videos) => {
            let mut res = rp.query().music_search_videos(&query).await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
        Some(MusicSearchCategory::Artists) => {
            let mut res = rp.query().music_search_artists(&query).await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
        Some(MusicSearchCategory::Albums) => {
            let mut res = rp.query().music_search_albums(&query).await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
        Some(MusicSearchCategory::PlaylistsYtm | MusicSearchCategory::PlaylistsCommunity) => {
            let mut res = rp
                .query()
                .music_search_playlists(
                    &query,
                    music == Some(MusicSearchCategory::PlaylistsCommunity),
                )
                .await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
        Some(MusicSearchCategory::Users) => {
            let mut res = rp.query().music_search_users(&query).await?;
            res.items.extend_limit(rp.query(), limit).await?;
            print_music_search(&res, format, pretty, false)?;
        }
    }
    Ok(())
}
