//! Printing of the results

use std::io::{self, Write};

use owo_colors::{OwoColorize, Style};
use quick_xml::Writer;
use rustypipe::model::richtext::{RichText, TextComponent};
use rustypipe::model::traits::YtEntity;
use rustypipe::model::{ArtistId, Comment, MusicSearchResult, TrackItem, UrlTarget, Verification};
use serde::Serialize;

use crate::args::{Format, SubscriptionFormat};

/// Text on the terminal, which takes control characters in titles and comments as commands
pub(crate) mod terminal {
    /// Print a text without control characters
    macro_rules! paint {
        ($($arg:tt)*) => {
            anstream::print!("{}", $crate::output::terminal::clean(&format!($($arg)*)))
        };
    }

    /// Print a line without control characters
    macro_rules! paintln {
        ($($arg:tt)*) => {
            anstream::println!("{}", $crate::output::terminal::clean(&format!($($arg)*)))
        };
    }

    pub(crate) use {paint, paintln};

    /// Remove control characters, except line breaks, tabs and the codes for colors and
    /// text styles
    pub(crate) fn clean(text: &str) -> String {
        let mut cleaned = String::with_capacity(text.len());
        for (i, part) in text.split('\u{1b}').enumerate() {
            if i > 0 && starts_with_style(part) {
                cleaned.push('\u{1b}');
            }
            cleaned.extend(
                part.chars()
                    .filter(|c| matches!(c, '\n' | '\t') || !c.is_control()),
            );
        }
        cleaned
    }

    /// Whether the text after an escape character is a style code, e.g. `[1;32m`
    fn starts_with_style(text: &str) -> bool {
        text.strip_prefix('[')
            .and_then(|text| text.split_once('m'))
            .is_some_and(|(code, _)| code.bytes().all(|b| b.is_ascii_digit() || b == b';'))
    }

    /// Remove all control characters
    pub(crate) fn single_line(text: &str) -> String {
        text.chars().filter(|c| !c.is_control()).collect()
    }
}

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
    write_data(io::stdout().lock(), data, format, pretty)
}

fn write_data<T: Serialize>(
    mut output: impl Write,
    data: &T,
    format: Format,
    pretty: bool,
) -> anyhow::Result<()> {
    match format {
        Format::Json => output.write_all(to_json(data, pretty)?.as_bytes())?,
        Format::Yaml => serde_yaml::to_writer(&mut output, data)?,
    }
    // The standard output keeps an unfinished line and ignores errors when the program ends
    output.flush()?;
    Ok(())
}

/// JSON with all control characters escaped. `serde_json` leaves out U+007F to U+009F, some of
/// which start terminal commands.
fn to_json<T: Serialize>(data: &T, pretty: bool) -> anyhow::Result<String> {
    let json = if pretty {
        serde_json::to_string_pretty(data)?
    } else {
        serde_json::to_string(data)?
    };
    // They can only be inside of strings
    let mut escaped = String::with_capacity(json.len());
    for c in json.chars() {
        if matches!(c, '\u{7f}'..='\u{9f}') {
            escaped.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            escaped.push(c);
        }
    }
    Ok(escaped)
}

pub fn print_entities(items: &[impl YtEntity], with_type: bool) {
    for e in items {
        print_entity(e, with_type);
    }
}

pub fn print_entity(e: &impl YtEntity, with_type: bool) {
    if with_type {
        if let Some(t) = e.music_item_type() {
            terminal::paint!("{: >8} ", format!("{t:?}").dimmed());
        }
    }
    terminal::paint!("[{}] {}", e.id(), e.name().bold());
    if let Some(n) = e.channel_name() {
        terminal::paint!(" - {}", n.cyan());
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
                                        let name = terminal::single_line(itm.name());
                                        let id = terminal::single_line(itm.id());
                                        writer
                                            .create_element("outline")
                                            .with_attributes([
                                                ("text", name.as_str()),
                                                ("title", name.as_str()),
                                                ("type", "rss"),
                                                ("xmlUrl", &format!("https://www.youtube.com/feeds/videos.xml?channel_id={id}")),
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
            terminal::paint!("{} ", format!("{n:02}").yellow().bold());
        }
        terminal::paint!("[{}] {} - ", t.id, t.name.bold());
        print_artists(&t.artists);
        print_duration(t.duration);
        println!();
    }
}

/// Notice for a list that goes on after the items in use, `None` if they are all
pub fn cut_notice(n_used: usize, n_fetched: usize, exhausted: bool) -> Option<String> {
    (n_used < n_fetched || !exhausted)
        .then(|| format!("only the first {n_used} items, there may be more (see --limit)"))
}

/// A number for the text output. An unknown one is not shown as zero.
pub fn number_or_unknown(number: Option<impl ToString>) -> String {
    match number {
        Some(number) => number.to_string(),
        None => "unknown".to_owned(),
    }
}

pub fn print_artists(artists: &[ArtistId]) {
    for (i, a) in artists.iter().enumerate() {
        if i > 0 {
            print!(", ");
        }
        terminal::paint!("{}", a.name.cyan());
        if let Some(id) = &a.id {
            terminal::paint!(" [{id}]");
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
            terminal::paint!("{}", format!("{hours:02}:").yellow());
        }
        terminal::paint!("{}", format!("{minutes:02}:{seconds:02}").yellow());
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
                terminal::paintln!("Did you mean `{}`?", corr.magenta());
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
            terminal::paintln!("{}", desc.trim());
        }
    }
}

pub fn print_h1(title: &str) {
    terminal::paintln!("{}", format!("{title}:").on_green().black());
}

pub fn print_h2(title: &str) {
    terminal::paintln!("\n{}", format!("{title}:").green().underline());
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
            terminal::paint!("{} [{}]", author.name.cyan(), author.id);
            print_verification(author.verification);
        } else {
            terminal::paint!("{}", "Unknown author".magenta());
        }
        if c.by_owner {
            print!(" (Owner)");
        }
        println!();
        print_richtext(&c.text);
        terminal::paint!("{} {}", "Likes:".blue(), number_or_unknown(c.like_count));
        if c.hearted {
            terminal::paint!(" {}", "♥".red());
        }
        println!();
        if let Some(ctoken) = &c.replies.ctoken {
            terminal::paintln!("replies:{ctoken}");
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
                    terminal::paint!("{}", text.style(text_style));
                }
            }
            TextComponent::Web { url, .. } => {
                terminal::paint!("{}", url.underline());
            }
            TextComponent::YouTube { text, target } => {
                if matches!(target, UrlTarget::Channel { .. }) {
                    terminal::paint!("{}", text.cyan());
                } else {
                    terminal::paint!("{}", target.to_url().underline());
                }
            }
            _ => {}
        }
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_commands_are_removed() {
        // Window title, clear screen (also as one character), carriage return
        assert_eq!(
            terminal::clean("a\u{1b}]0;x\u{7}b\u{1b}[2Jc\u{9b}2Jd\re"),
            "a]0;xb[2Jc2Jde"
        );
        let styled = format!("{}\n\té猫", "a".green().bold());
        assert_eq!(terminal::clean(&styled), styled);
        assert_eq!(terminal::single_line("a\u{1b}[1m\nb"), "a[1mb");
    }

    #[test]
    fn unwritten_output_is_an_error() {
        /// A full disk
        struct Full;

        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("no space left"))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        for format in [Format::Json, Format::Yaml] {
            // Buffered like the standard output
            write_data(io::BufWriter::new(Full), &["a"], format, false).unwrap_err();
        }
    }

    #[test]
    fn cut_lists_are_noticed() {
        assert_eq!(cut_notice(5, 5, true), None);
        assert!(cut_notice(5, 6, true).is_some(), "one item is left out");
        assert!(cut_notice(5, 5, false).is_some(), "there is another page");
    }

    #[test]
    fn unknown_number_is_not_zero() {
        assert_eq!(number_or_unknown(Some(0)), "0");
        assert_eq!(number_or_unknown(None::<u64>), "unknown");
    }

    #[test]
    fn json_escapes_all_controls() {
        let title = "\u{1b}[2J\u{9b}2J\u{7f}é";
        for pretty in [false, true] {
            let json = to_json(&[title], pretty).unwrap();
            assert!(
                !json.chars().any(|c| c.is_control() && c != '\n'),
                "got {json:?}"
            );
            let parsed = serde_json::from_str::<Vec<String>>(&json).unwrap();
            assert_eq!(parsed, [title]);
        }
    }
}
