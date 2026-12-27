//! Printing of the results

use std::io;

use owo_colors::{OwoColorize, Style};
use quick_xml::Writer;
use rustypipe::model::richtext::{RichText, TextComponent};
use rustypipe::model::traits::YtEntity;
use rustypipe::model::{ArtistId, Comment, MusicSearchResult, TrackItem, UrlTarget, Verification};
use serde::Serialize;

use crate::args::{Format, SubscriptionFormat};

#[derive(Serialize)]
struct NewpipeSubscriptions {
    app_version: &'static str,
    app_version_int: u16,
    subscriptions: Vec<NewpipeSubscription>,
}

#[derive(Serialize)]
struct NewpipeSubscription {
    service_id: u16,
    url: String,
    name: String,
}

/// Print the data in a machine-readable format, an error if the output cannot be written
pub fn print_data<T: Serialize>(data: &T, format: Format, pretty: bool) -> anyhow::Result<()> {
    let stdout = io::stdout().lock();
    match format {
        Format::Json if pretty => serde_json::to_writer_pretty(stdout, data)?,
        Format::Json => serde_json::to_writer(stdout, data)?,
        Format::Yaml => serde_yaml::to_writer(stdout, data)?,
    }
    Ok(())
}

pub fn print_entities(items: &[impl YtEntity], with_type: bool) {
    for e in items {
        print_entity(e, with_type);
    }
}

pub fn print_entity(e: &impl YtEntity, with_type: bool) {
    if with_type {
        if let Some(t) = e.music_item_type() {
            anstream::print!("{: >8} ", format!("{t:?}").dimmed());
        }
    }
    anstream::print!("[{}] {}", e.id(), e.name().bold());
    if let Some(n) = e.channel_name() {
        anstream::print!(" - {}", n.cyan());
    }
    println!();
}

pub fn fmt_print_entities<T: YtEntity + Serialize>(
    items: &[T],
    format: Option<Format>,
    pretty: bool,
    title: &str,
) -> anyhow::Result<()> {
    match format {
        Some(format) => print_data(&items, format, pretty)?,
        None => {
            print_h1(title);
            print_entities(items, false);
        }
    }
    Ok(())
}

pub fn fmt_print_tracks(
    tracks: &[TrackItem],
    format: Option<Format>,
    pretty: bool,
    title: &str,
) -> anyhow::Result<()> {
    match format {
        Some(format) => print_data(&tracks, format, pretty)?,
        None => {
            print_h1(title);
            print_tracks(tracks);
        }
    }
    Ok(())
}

pub fn fmt_print_subscriptions<T: YtEntity + Serialize>(
    items: &[T],
    format: Option<SubscriptionFormat>,
    pretty: bool,
    title: &str,
) -> anyhow::Result<()> {
    match format {
        Some(SubscriptionFormat::Newpipe) => {
            let subscriptions = items
                .iter()
                .map(|itm| NewpipeSubscription {
                    service_id: 0,
                    url: format!("https://www.youtube.com/channel/{}", itm.id()),
                    name: itm.name().to_owned(),
                })
                .collect();
            let data = NewpipeSubscriptions {
                app_version: "0.24.1",
                app_version_int: 991,
                subscriptions,
            };
            print_data(&data, Format::Json, pretty)?;
        }
        Some(SubscriptionFormat::Opml) => {
            let mut writer = if pretty {
                Writer::new_with_indent(io::stdout(), ' ', 2)
            } else {
                Writer::new(io::stdout())
            };
            writer
                .create_element("opml")
                .with_attribute(("version", "1.1"))
                .write_inner_content(|writer| {
                    writer
                        .create_element("body")
                        .write_inner_content(|writer| {
                            writer
                                .create_element("outline")
                                .with_attributes([
                                    ("text", title),
                                    ("title", title),
                                ])
                                .write_inner_content(|writer| {
                                    for itm in items {
                                        writer
                                            .create_element("outline")
                                            .with_attributes([
                                                ("text", itm.name()),
                                                ("title", itm.name()),
                                                ("type", "rss"),
                                                ("xmlUrl", &format!("https://www.youtube.com/feeds/videos.xml?channel_id={}", itm.id())),
                                            ])
                                            .write_empty()?;
                                    }
                                    Ok(())
                                })?;
                            Ok(())
                        })?;
                    Ok(())
                })?;
            println!();
        }
        Some(format) => print_data(&items, format.into(), pretty)?,
        None => {
            print_h1(title);
            print_entities(items, false);
        }
    }
    Ok(())
}

pub fn print_tracks(tracks: &[TrackItem]) {
    for t in tracks {
        if let Some(n) = t.track_nr {
            anstream::print!("{} ", format!("{n:02}").yellow().bold());
        }
        anstream::print!("[{}] {} - ", t.id, t.name.bold());
        print_artists(&t.artists);
        print_duration(t.duration);
        println!();
    }
}

pub fn print_artists(artists: &[ArtistId]) {
    for (i, a) in artists.iter().enumerate() {
        if i > 0 {
            print!(", ");
        }
        anstream::print!("{}", a.name.cyan());
        if let Some(id) = &a.id {
            print!(" [{id}]");
        }
    }
}

pub fn print_duration(duration: Option<u32>) {
    if let Some(d) = duration {
        print!(" ");
        let hours = d / 3600;
        let minutes = (d / 60) % 60;
        let seconds = d % 60;
        if hours > 0 {
            anstream::print!("{}", format!("{hours:02}:").yellow());
        }
        anstream::print!("{}", format!("{minutes:02}:{seconds:02}").yellow());
    }
}

pub fn print_music_search<T: Serialize + YtEntity>(
    data: &MusicSearchResult<T>,
    format: Option<Format>,
    pretty: bool,
    with_type: bool,
) -> anyhow::Result<()> {
    match format {
        Some(format) => print_data(data, format, pretty)?,
        None => {
            print_h1("Music search");
            if let Some(corr) = &data.corrected_query {
                anstream::println!("Did you mean `{}`?", corr.magenta());
            }
            print_entities(&data.items.items, with_type);
        }
    }
    Ok(())
}

pub fn print_description(desc: Option<String>) {
    if let Some(desc) = desc {
        if !desc.is_empty() {
            print_h2("Description");
            println!("{}", desc.trim());
        }
    }
}

pub fn print_h1(title: &str) {
    anstream::println!("{}", format!("{title}:").on_green().black());
}

pub fn print_h2(title: &str) {
    anstream::println!("\n{}", format!("{title}:").green().underline());
}

pub fn print_verification(verification: Verification) {
    match verification {
        Verification::None => {}
        Verification::Verified => print!(" ✓"),
        Verification::Artist => print!(" ♪"),
    }
}

pub fn print_comments(comments: &[Comment]) {
    print_h2("Comments");
    for c in comments {
        if let Some(author) = &c.author {
            anstream::print!("{} [{}]", author.name.cyan(), author.id);
            print_verification(author.verification);
        } else {
            anstream::print!("{}", "Unknown author".magenta());
        }
        if c.by_owner {
            print!(" (Owner)");
        }
        println!();
        print_richtext(&c.text);
        anstream::print!("{} {}", "Likes:".blue(), c.like_count.unwrap_or_default());
        if c.hearted {
            anstream::print!(" {}", "♥".red());
        }
        println!();
        if let Some(ctoken) = &c.replies.ctoken {
            println!("replies:{ctoken}");
        }
        println!();
    }
}

pub fn print_richtext(text: &RichText) {
    for c in &text.0 {
        match c {
            TextComponent::Text { text, style } => {
                if !text.is_empty() {
                    let mut text_style = Style::new();

                    if style.bold {
                        text_style = text_style.bold();
                    }
                    if style.italic {
                        text_style = text_style.italic();
                    }
                    if style.strikethrough {
                        text_style = text_style.strikethrough();
                    }
                    anstream::print!("{}", text.style(text_style));
                }
            }
            TextComponent::Web { url, .. } => {
                anstream::print!("{}", url.underline());
            }
            TextComponent::YouTube { text, target } => {
                if matches!(target, UrlTarget::Channel { .. }) {
                    anstream::print!("{}", text.cyan());
                } else {
                    anstream::print!("{}", target.to_url().underline());
                }
            }
            _ => {}
        }
    }
    println!();
}
