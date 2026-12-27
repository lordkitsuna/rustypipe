use std::borrow::Cow;
use std::convert::TryFrom;

use serde::{Deserialize, Deserializer};
use serde_with::{serde_as, DefaultOnError, DeserializeAs, VecSkipError};

use crate::client::response::url_endpoint::{
    MusicPage, MusicPageType, MusicVideoType, NavigationEndpoint, OnTap, PageType,
};
use crate::client::response::AttachmentRun;
use crate::model::richtext::Style;
use crate::model::{AlbumId, ArtistId, ChannelId, ChannelTag, UrlTarget, Verification};
use crate::util;

/// # Text
///
/// The YouTube API has multiple ways of outputting text. This deserializer
/// is an attempt to unify them.
///
/// ```json
/// {
///   "text": "Hello World"
/// }
/// ```
///
/// ```json
/// {
///   "simpleText": "Hello World"
/// }
/// ```
///
/// Multiple "runs" aka components of text should be joined together
/// ```json
/// {
///   "runs": [
///     {"text": "Hello"},
///     {"text": " World"},
///   ]
/// }
/// ```
///

#[serde_as]
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Text {
    Simple {
        #[serde(alias = "simpleText", alias = "content")]
        text: String,
    },
    Multiple {
        #[serde_as(as = "Vec<Text>")]
        runs: Vec<String>,
    },
    Str(String),
}

impl<'de> DeserializeAs<'de, String> for Text {
    fn deserialize_as<D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = Text::deserialize(deserializer)?;
        match text {
            Text::Simple { text } | Text::Str(text) => Ok(text),
            Text::Multiple { runs } => Ok(runs.join("")),
        }
    }
}

impl<'de> DeserializeAs<'de, Vec<String>> for Text {
    fn deserialize_as<D>(deserializer: D) -> Result<Vec<String>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = Text::deserialize(deserializer)?;
        match text {
            Text::Simple { text } | Text::Str(text) => Ok(vec![text]),
            Text::Multiple { runs } => Ok(runs),
        }
    }
}

/// # TextComponent
///
/// Some texts on the YouTube website include links. These can be links to
/// other YouTube entities (Channels, Videos) as well as websites.
///
/// Texts with links are mapped as a list of text components.
#[derive(Default, Debug, Clone)]
pub(crate) struct TextComponents(pub Vec<TextComponent>);

#[derive(Debug, Clone)]
pub(crate) enum TextComponent {
    Video {
        text: String,
        video_id: String,
        start_time: u32,
        vtype: MusicVideoType,
    },
    Browse {
        text: String,
        page_type: PageType,
        browse_id: String,
        verification: Verification,
    },
    Web {
        text: String,
        url: String,
    },
    Text {
        text: String,
        style: Style,
    },
}

/// YouTube's representation of a text with links. It consists of multiple
/// runs aka components, which can be simple strings or links.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RichTextInternal {
    #[serde(default)]
    runs: Vec<RichTextRun>,
    /// A text without links and styles may be a plain string instead
    simple_text: Option<String>,
}

/// TextLinkRun is a single component from a YouTube text with links
#[serde_as]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RichTextRun {
    text: String,
    #[serde(default)]
    #[serde_as(as = "DefaultOnError")]
    navigation_endpoint: Option<NavigationEndpoint>,
    #[serde(default)]
    bold: bool,
    #[serde(default, rename = "italics")]
    italic: bool,
    #[serde(default)]
    strikethrough: bool,
}

/// This is a new rich text representation format that YouTube is A/B testing
/// at the moment. It consists of the full text and an array of ranges describing
/// the links.
#[serde_as]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttributedText {
    content: String,
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    command_runs: Vec<CommandRun>,
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    style_runs: Vec<StyleRun>,
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    attachment_runs: Vec<AttachmentRun>,
}

#[serde_as]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandRun {
    start_index: usize,
    length: usize,
    on_tap: OnTap,
    #[serde(default)]
    #[serde_as(as = "DefaultOnError<_>")]
    on_tap_options: Option<AttributedTextOnTapOptions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StyleRun {
    start_index: usize,
    length: usize,
    #[serde(default)]
    weight_label: WeightLabel,
    #[serde(default)]
    italic: bool,
    #[serde(default)]
    strikethrough: Strikethrough,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum WeightLabel {
    FontWeightMedium,
    #[default]
    #[serde(other)]
    FontWeightNormal,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Strikethrough {
    LineStyleSingle,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttributedTextOnTapOptions {
    accessibility_info: AccessibilityInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessibilityInfo {
    accessibility_label: String,
}

struct AttributedTextRun {
    start_index: usize,
    length: usize,
    content: AttributedTextRunContent,
}

enum AttributedTextRunContent {
    Link(NavigationEndpoint, Option<String>),
    Style(Style),
}

impl From<RichTextRun> for TextComponent {
    fn from(run: RichTextRun) -> Self {
        map_text_component(
            run.text,
            Style {
                bold: run.bold,
                italic: run.italic,
                strikethrough: run.strikethrough,
            },
            run.navigation_endpoint,
            Verification::None,
        )
    }
}

impl From<CommandRun> for AttributedTextRun {
    fn from(value: CommandRun) -> Self {
        Self {
            start_index: value.start_index,
            length: value.length,
            content: AttributedTextRunContent::Link(
                value.on_tap.innertube_command,
                value
                    .on_tap_options
                    .map(|o| o.accessibility_info.accessibility_label),
            ),
        }
    }
}

impl StyleRun {
    fn style(&self) -> Style {
        Style {
            bold: matches!(self.weight_label, WeightLabel::FontWeightMedium),
            italic: self.italic,
            strikethrough: matches!(self.strikethrough, Strikethrough::LineStyleSingle),
        }
    }

    fn end_index(&self) -> usize {
        self.start_index.saturating_add(self.length)
    }
}

/// Join links and styles, which may overlap, to a list of runs that do not, in the order
/// of the text. Links stay whole and have no style.
fn join_runs(links: Vec<CommandRun>, mut styles: Vec<StyleRun>) -> Vec<AttributedTextRun> {
    let mut links = links
        .into_iter()
        .map(AttributedTextRun::from)
        .collect::<Vec<_>>();
    links.sort_by_key(|link| link.start_index);
    styles.sort_by_key(|run| run.start_index);

    // The style can only change at these places
    let mut bounds = styles
        .iter()
        .filter(|run| run.style().is_styled())
        .flat_map(|run| [run.start_index, run.end_index()])
        .collect::<Vec<_>>();
    if bounds.is_empty() {
        return links;
    }
    for link in &links {
        bounds.extend([
            link.start_index,
            link.start_index.saturating_add(link.length),
        ]);
    }
    bounds.sort_unstable();
    bounds.dedup();

    // The answer decides how many runs there are, so go through them only once. Of all runs
    // that began so far, the one that ends last tells whether a place is covered.
    let mut next_links = links.iter().peekable();
    let mut next_styles = styles.iter().peekable();
    let mut links_end = 0;
    let mut bold_end = 0;
    let mut italic_end = 0;
    let mut strikethrough_end = 0;

    let mut runs: Vec<AttributedTextRun> = Vec::new();
    for (start, end) in bounds.iter().copied().zip(bounds.iter().copied().skip(1)) {
        while let Some(link) = next_links.next_if(|link| link.start_index <= start) {
            links_end = links_end.max(link.start_index.saturating_add(link.length));
        }
        while let Some(run) = next_styles.next_if(|run| run.start_index <= start) {
            let style = run.style();
            if style.bold {
                bold_end = bold_end.max(run.end_index());
            }
            if style.italic {
                italic_end = italic_end.max(run.end_index());
            }
            if style.strikethrough {
                strikethrough_end = strikethrough_end.max(run.end_index());
            }
        }
        if start < links_end {
            continue;
        }
        let style = Style {
            bold: start < bold_end,
            italic: start < italic_end,
            strikethrough: start < strikethrough_end,
        };
        if style.is_styled() {
            runs.push(AttributedTextRun {
                start_index: start,
                length: end - start,
                content: AttributedTextRunContent::Style(style),
            });
        }
    }
    runs.extend(links);
    runs.sort_by_key(|run| run.start_index);
    runs
}

/// Map a single component of a rich text
fn map_text_component(
    text: String,
    style: Style,
    nav: Option<NavigationEndpoint>,
    verification: Verification,
) -> TextComponent {
    match nav {
        Some(NavigationEndpoint::Watch { watch_endpoint }) => TextComponent::Video {
            text,
            video_id: watch_endpoint.video_id,
            start_time: watch_endpoint.start_time_seconds,
            vtype: watch_endpoint
                .watch_endpoint_music_supported_configs
                .watch_endpoint_music_config
                .music_video_type,
        },
        Some(NavigationEndpoint::Browse {
            browse_endpoint,
            command_metadata,
        }) => TextComponent::Browse {
            page_type: match &browse_endpoint.browse_endpoint_context_supported_configs {
                Some(bc) => bc.browse_endpoint_context_music_config.page_type,
                None => match &command_metadata {
                    Some(cm) => cm.web_command_metadata.web_page_type,
                    None => return TextComponent::Text { text, style },
                },
            },
            text,
            browse_id: browse_endpoint.browse_id,
            verification,
        },
        Some(NavigationEndpoint::Url { url_endpoint }) => TextComponent::Web {
            text,
            url: url_endpoint.url,
        },
        Some(NavigationEndpoint::WatchPlaylist {
            watch_playlist_endpoint,
        }) => TextComponent::Browse {
            text,
            page_type: PageType::Playlist,
            browse_id: watch_playlist_endpoint.playlist_id,
            verification,
        },
        None | Some(NavigationEndpoint::CreatePlaylist { .. }) => {
            TextComponent::Text { text, style }
        }
    }
}

impl<'de> Deserialize<'de> for TextComponent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = RichTextInternal::deserialize(deserializer)?;
        text.runs
            .into_iter()
            .next()
            .map(TextComponent::from)
            .ok_or(serde::de::Error::invalid_length(0, &"at least 1"))
    }
}

impl<'de> Deserialize<'de> for TextComponents {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = RichTextInternal::deserialize(deserializer)?;
        let mut components = text
            .runs
            .into_iter()
            .map(TextComponent::from)
            .collect::<Vec<_>>();
        if components.is_empty() {
            components.extend(
                text.simple_text
                    .filter(|text| !text.is_empty())
                    .map(TextComponent::new),
            );
        }
        Ok(Self(components))
    }
}

/// Prepare the text between two runs: no leading zero-width space, but a space after a link
/// which lost its own when it was trimmed
fn process_txt_before(link_lost_space: bool, txt_before: Cow<'_, str>) -> String {
    // YouTube sometimes inserts zero-width spaces at the start of comments
    let txt_before = match txt_before.strip_prefix('\u{200b}') {
        Some(t) => Cow::Borrowed(t),
        None => txt_before,
    };
    if link_lost_space && !txt_before.starts_with(char::is_whitespace) {
        format!(" {txt_before}")
    } else {
        txt_before.into_owned()
    }
}

/// Map a link in an [`AttributedText`]
///
/// The link text is trimmed:
/// 3xnbsp, (/ •), nbsp, Name, 2xnbsp
/// - Channel: `\u{a0}\u{a0}\u{a0}/\u{a0}aespa\u{a0}\u{a0}`
/// - Video: `\u{a0}\u{a0}\u{a0}•\u{a0}aespa\u{a0}에스파\u{a0}'Black\u{a0}...\u{a0}\u{a0}`
fn map_link(
    text: &str,
    link: NavigationEndpoint,
    label: Option<&str>,
    verification: Verification,
) -> TextComponent {
    // Replace no-break spaces, trim off whitespace and prefix character
    let text = text.trim().replace('\u{a0}', " ");

    let text = match text.strip_prefix(['/', '•']) {
        Some(name) => {
            let name = name.trim_start();
            // Prefix chip-style web links with the service name from accessibility label
            // Example: `Twitter: aespa_official`
            let service = match (&link, label) {
                (NavigationEndpoint::Url { .. }, Some(label)) => label.split_whitespace().next(),
                _ => None,
            };
            match service {
                Some(service) => format!("{service}: {name}"),
                None => name.to_owned(),
            }
        }
        None => text,
    };
    map_text_component(text, Style::default(), Some(link), verification)
}

impl<'de> DeserializeAs<'de, TextComponents> for AttributedText {
    fn deserialize_as<D>(deserializer: D) -> Result<TextComponents, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = AttributedText::deserialize(deserializer)?;

        let mut i_utf16 = 0;
        let mut chars = text.content.chars();

        // Take a string from the char iterator until the given
        // UTF-16 index. This mimics the Javascript substring behavior.
        let mut take_chars = |until: usize| {
            if until <= i_utf16 {
                return String::new();
            }

            // The index comes from the answer: do not reserve more than there is text left
            let mut buf = String::with_capacity((until - i_utf16).min(chars.as_str().len()));
            for c in chars.by_ref() {
                buf.push(c);

                // is character on Basic Multilingual Plane -> 16bit in UTF-16,
                // counts as 1 JS character, otherwise 32bit, counts as 2 JS characters
                if (c as u32) > 0xffff {
                    i_utf16 += 1;
                };
                i_utf16 += 1;

                if i_utf16 >= until {
                    break;
                }
            }
            buf
        };

        let runs = join_runs(text.command_runs, text.style_runs);
        let verification = text
            .attachment_runs
            .into_iter()
            .next()
            .map(Verification::from)
            .unwrap_or_default();
        let mut components: Vec<TextComponent> = Vec::with_capacity(runs.len() + 1);
        let mut link_lost_space = false;

        for run in runs {
            let txt_before = take_chars(run.start_index);
            let txt_run = take_chars(run.start_index.saturating_add(run.length));
            // A link is trimmed below, styled text keeps its own space
            let has_space = txt_before.is_empty()
                && matches!(run.content, AttributedTextRunContent::Style(_))
                && txt_run.starts_with(char::is_whitespace);
            let txt_before = if has_space {
                txt_before
            } else {
                process_txt_before(link_lost_space, txt_before.into())
            };

            if !txt_before.is_empty() {
                components.push(TextComponent::new(txt_before));
            }
            components.push(match run.content {
                AttributedTextRunContent::Link(link, label) => {
                    link_lost_space = txt_run.ends_with(char::is_whitespace);
                    map_link(&txt_run, link, label.as_deref(), verification)
                }
                AttributedTextRunContent::Style(style) => {
                    link_lost_space = false;
                    map_text_component(txt_run, style, None, verification)
                }
            })
        }

        let end = chars.as_str();
        if !end.is_empty() {
            let end = process_txt_before(link_lost_space, end.into());
            if !end.is_empty() {
                components.push(TextComponent::new(end));
            }
        }

        Ok(TextComponents(components))
    }
}

impl<'de> DeserializeAs<'de, TextComponent> for AttributedText {
    fn deserialize_as<D>(deserializer: D) -> Result<TextComponent, D::Error>
    where
        D: Deserializer<'de>,
    {
        let components: TextComponents = AttributedText::deserialize_as(deserializer)?;
        components
            .0
            .into_iter()
            .next()
            .ok_or(serde::de::Error::invalid_length(0, &"at least 1"))
    }
}

impl<'de> DeserializeAs<'de, String> for AttributedText {
    fn deserialize_as<D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        let components: TextComponents = AttributedText::deserialize_as(deserializer)?;
        Ok(components
            .0
            .into_iter()
            .fold(String::new(), |acc, c| acc + c.as_str()))
    }
}

impl TryFrom<TextComponent> for ChannelId {
    type Error = ();

    fn try_from(value: TextComponent) -> Result<Self, Self::Error> {
        match value {
            TextComponent::Browse {
                text,
                page_type: PageType::Channel | PageType::Artist,
                browse_id,
                ..
            } => Ok(ChannelId {
                id: browse_id,
                name: text,
            }),
            _ => Err(()),
        }
    }
}

impl TryFrom<TextComponent> for ChannelTag {
    type Error = ();

    fn try_from(value: TextComponent) -> Result<Self, Self::Error> {
        match value {
            TextComponent::Browse {
                text,
                page_type: PageType::Channel | PageType::Artist,
                browse_id,
                verification,
            } => Ok(ChannelTag {
                id: browse_id,
                name: text,
                avatar: Vec::new(),
                verification,
                subscriber_count: None,
            }),
            _ => Err(()),
        }
    }
}

impl TryFrom<TextComponent> for AlbumId {
    type Error = ();

    fn try_from(value: TextComponent) -> Result<Self, Self::Error> {
        match value {
            TextComponent::Browse {
                text,
                page_type: PageType::Album,
                browse_id,
                ..
            } => Ok(Self {
                id: browse_id,
                name: text,
            }),
            _ => Err(()),
        }
    }
}

impl From<TextComponent> for ArtistId {
    fn from(component: TextComponent) -> Self {
        match component {
            TextComponent::Browse {
                text,
                page_type,
                browse_id,
                ..
            } => match page_type {
                PageType::Channel | PageType::Artist => Self {
                    id: Some(browse_id),
                    name: text,
                },
                _ => Self {
                    id: None,
                    name: text,
                },
            },
            TextComponent::Video { text, .. }
            | TextComponent::Web { text, .. }
            | TextComponent::Text { text, .. } => Self {
                id: None,
                name: text,
            },
        }
    }
}

impl From<TextComponent> for crate::model::richtext::TextComponent {
    fn from(component: TextComponent) -> Self {
        match component {
            TextComponent::Video {
                text,
                video_id,
                start_time,
                ..
            } => Self::YouTube {
                text,
                target: UrlTarget::Video {
                    id: video_id,
                    start_time,
                },
            },
            TextComponent::Browse {
                text,
                page_type,
                browse_id,
                ..
            } => match page_type.to_url_target(browse_id) {
                Some(target) => Self::YouTube { text, target },
                None => Self::Text {
                    text,
                    style: Default::default(),
                },
            },
            TextComponent::Web { text, url } => Self::Web {
                text,
                url: util::sanitize_yt_url(&url),
            },
            TextComponent::Text { text, style } => Self::Text { text, style },
        }
    }
}

impl From<TextComponents> for crate::model::richtext::RichText {
    fn from(components: TextComponents) -> Self {
        Self(components.0.into_iter().map(TextComponent::into).collect())
    }
}

impl TextComponent {
    pub fn new<S: Into<String>>(s: S) -> Self {
        Self::Text {
            text: s.into(),
            style: Style::default(),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            TextComponent::Video { text, .. }
            | TextComponent::Browse { text, .. }
            | TextComponent::Web { text, .. }
            | TextComponent::Text { text, .. } => text,
        }
    }

    pub fn into_string(self) -> String {
        match self {
            TextComponent::Video { text, .. }
            | TextComponent::Browse { text, .. }
            | TextComponent::Web { text, .. }
            | TextComponent::Text { text, .. } => text,
        }
    }

    pub fn music_page(self) -> Option<MusicPage> {
        match self {
            TextComponent::Video {
                video_id, vtype, ..
            } => Some(MusicPage {
                id: video_id,
                typ: MusicPageType::Track { vtype },
            }),
            TextComponent::Browse {
                page_type,
                browse_id,
                ..
            } => Some(MusicPage::from_browse(browse_id, page_type)),
            _ => None,
        }
    }
}

impl From<TextComponent> for String {
    fn from(value: TextComponent) -> Self {
        match value {
            TextComponent::Video { text, .. }
            | TextComponent::Browse { text, .. }
            | TextComponent::Web { text, .. }
            | TextComponent::Text { text, .. } => text,
        }
    }
}

impl TextComponents {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|c| c.as_str().is_empty())
    }

    /// Return the string representation of the first text component
    pub fn first_str(&self) -> &str {
        self.0
            .first()
            .map(TextComponent::as_str)
            .unwrap_or_default()
    }

    /// Split the text components using the given separation string.
    ///
    /// Example: `["Abc", "-", "Hello", "World", "-", "Xyz"]` ->
    /// `["Abc"], ["Hello", "World"], ["Xyz"]`
    pub fn split(self, separator: &str) -> Vec<TextComponents> {
        let mut buf = Vec::new();
        let mut inner = Vec::new();

        for c in self.0 {
            if c.as_str() == separator {
                if !inner.is_empty() {
                    buf.push(TextComponents(inner));
                    inner = Vec::new();
                }
            } else {
                inner.push(c);
            }
        }

        if !inner.is_empty() {
            buf.push(TextComponents(inner));
        }

        buf
    }
}

impl std::fmt::Display for TextComponents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for t in &self.0 {
            f.write_str(t.as_str())?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccessibilityText {
    accessibility_data: AccessibilityData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessibilityData {
    label: String,
}

impl<'de> DeserializeAs<'de, String> for AccessibilityText {
    fn deserialize_as<D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = AccessibilityText::deserialize(deserializer)?;
        Ok(text.accessibility_data.label)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufReader;
    use std::time::{Duration, Instant};

    use path_macro::path;
    use rstest::rstest;
    use serde::Deserialize;
    use serde_with::serde_as;

    use super::*;
    use crate::util::tests::TESTFILES;

    #[rstest]
    #[case(
        r#"{
            "txt": {
                "text": "Hello World"
            }
        }"#,
        vec!["Hello World"]
    )]
    #[case(
        r#"{
            "txt": {
                "simpleText": "Hello World"
            }
        }"#,
        vec!["Hello World"]
    )]
    #[case(
        r#"{
            "txt": {
                "runs": [
                    {
                        "text": "Abo für "
                    },
                    {
                     "text": "MBCkpop"
                    },
                    {
                        "text": " beenden?"
                    }
                ]
            }
        }"#,
        vec!["Abo für ", "MBCkpop", " beenden?"]
    )]
    #[case(r#"{"txt":"Hello World"}"#, vec!["Hello World"])]
    fn t_deserialize_text(#[case] test_json: &str, #[case] exp: Vec<&str>) {
        #[serde_as]
        #[derive(Deserialize)]
        struct S {
            #[serde_as(as = "Text")]
            txt: String,
        }

        #[serde_as]
        #[derive(Deserialize)]
        struct SVec {
            #[serde_as(as = "Text")]
            txt: Vec<String>,
        }

        let res_str = serde_json::from_str::<S>(test_json).unwrap();
        let res_vec = serde_json::from_str::<SVec>(test_json).unwrap();

        assert_eq!(res_str.txt, exp.join(""));
        assert_eq!(res_vec.txt, exp);
    }

    #[derive(Debug, Deserialize)]
    #[expect(dead_code, reason = "the link is only read through Debug")]
    struct SLink {
        ln: TextComponent,
    }

    #[derive(Debug, Deserialize)]
    struct SLinks {
        ln: TextComponents,
    }

    #[serde_as]
    #[derive(Debug, Deserialize)]
    struct SAttributed {
        #[serde_as(as = "AttributedText")]
        ln: TextComponents,
    }

    #[test]
    fn t_link_video() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "DEEP",
                        "navigationEndpoint": {
                            "watchEndpoint": {
                                "videoId": "wZIoIgz5mbs"
                            }
                        }
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLink>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLink {
            ln: Video {
                text: "DEEP",
                video_id: "wZIoIgz5mbs",
                start_time: 0,
                vtype: Video,
            },
        }
        "###);
    }

    #[test]
    fn t_link_album() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "DEEP - The 1st Mini Album",
                        "navigationEndpoint": {
                            "browseEndpoint": {
                                "browseId": "MPREb_TKV2ccxsj5i",
                                "browseEndpointContextSupportedConfigs": {
                                    "browseEndpointContextMusicConfig": {
                                        "pageType": "MUSIC_PAGE_TYPE_ALBUM"
                                    }
                                }
                            }
                        }
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLink>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLink {
            ln: Browse {
                text: "DEEP - The 1st Mini Album",
                page_type: Album,
                browse_id: "MPREb_TKV2ccxsj5i",
                verification: None,
            },
        }
        "###);
    }

    #[test]
    fn t_link_channel() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "laserluca",
                        "navigationEndpoint": {
                            "commandMetadata": {
                                "webCommandMetadata": {
                                    "webPageType": "WEB_PAGE_TYPE_CHANNEL"
                                }
                            },
                            "browseEndpoint": {
                                "browseId": "UCmxc6kXbU1J-0pR2F3wIx9A"
                            }
                        }
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLink>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLink {
            ln: Browse {
                text: "laserluca",
                page_type: Channel,
                browse_id: "UCmxc6kXbU1J-0pR2F3wIx9A",
                verification: None,
            },
        }
        "###);
    }

    #[test]
    fn t_link_none() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "Hello World"
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLink>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLink {
            ln: Text {
                text: "Hello World",
                style: Style {
                    bold: false,
                    italic: false,
                    strikethrough: false,
                },
            },
        }
        "###);
    }

    #[test]
    fn t_link_web() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "Creative Commons",
                        "navigationEndpoint": {
                            "clickTrackingParams": "CJsBEM2rARgBIhMImKz9y6Oc-QIVTJpVCh3VrAYM",
                            "commandMetadata": {
                              "webCommandMetadata": {
                                "url": "https://www.youtube.com/t/creative_commons",
                                "webPageType": "WEB_PAGE_TYPE_UNKNOWN",
                                "rootVe": 83769
                              }
                            },
                            "urlEndpoint": {
                              "url": "https://www.youtube.com/t/creative_commons"
                            }
                        }
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLink>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLink {
            ln: Web {
                text: "Creative Commons",
                url: "https://www.youtube.com/t/creative_commons",
            },
        }
        "###);
    }

    #[test]
    fn t_links_artists() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    {
                        "text": "Roland Kaiser",
                        "navigationEndpoint": {
                            "clickTrackingParams": "CNAMEMn0AhgFIhMI3aq914Tn-QIVi9ARCB3w6w_p",
                            "browseEndpoint": {
                                "browseId": "UCtqi0viP-suK-okUQfaw8Ew",
                                    "browseEndpointContextSupportedConfigs": {
                                    "browseEndpointContextMusicConfig": {
                                        "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                                    }
                                }
                            }
                        }
                    },
                    { "text": " & " },
                    {
                        "text": "Maite Kelly",
                        "navigationEndpoint": {
                            "clickTrackingParams": "CNAMEMn0AhgFIhMI3aq914Tn-QIVi9ARCB3w6w_p",
                            "browseEndpoint": {
                                "browseId": "UCY06CayCwdaOd1CnDgjy6uw",
                                "browseEndpointContextSupportedConfigs": {
                                    "browseEndpointContextMusicConfig": {
                                        "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                                    }
                                }
                            }
                        }
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLinks>(test_json).unwrap();
        insta::assert_debug_snapshot!(res, @r###"
        SLinks {
            ln: TextComponents(
                [
                    Browse {
                        text: "Roland Kaiser",
                        page_type: Artist,
                        browse_id: "UCtqi0viP-suK-okUQfaw8Ew",
                        verification: None,
                    },
                    Text {
                        text: " & ",
                        style: Style {
                            bold: false,
                            italic: false,
                            strikethrough: false,
                        },
                    },
                    Browse {
                        text: "Maite Kelly",
                        page_type: Artist,
                        browse_id: "UCY06CayCwdaOd1CnDgjy6uw",
                        verification: None,
                    },
                ],
            ),
        }
        "###);
    }

    #[test]
    fn t_links_styled() {
        let test_json = r#"{
            "ln": {
                "runs": [
                    { "text": "bold", "bold": true },
                    { "text": "italic", "italics": true },
                    { "text": "gone", "strikethrough": true }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SLinks>(test_json).unwrap();
        let styles = res
            .ln
            .0
            .iter()
            .map(|c| match c {
                TextComponent::Text { style, .. } => {
                    (style.bold, style.italic, style.strikethrough)
                }
                _ => panic!("no text: {c:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            styles,
            [
                (true, false, false),
                (false, true, false),
                (false, false, true)
            ]
        );
    }

    #[test]
    fn t_links_empty() {
        let test_json = r#"{"ln": {}}"#;

        let res = serde_json::from_str::<SLinks>(test_json).unwrap();
        assert!(res.ln.0.is_empty());
    }

    #[test]
    fn t_links_simple_text() {
        let res = serde_json::from_str::<SLinks>(r#"{"ln": {"simpleText": "Hello"}}"#).unwrap();
        assert_eq!(res.ln.0.len(), 1);
        assert_eq!(res.ln.to_string(), "Hello");

        let res = serde_json::from_str::<SLinks>(r#"{"ln": {"simpleText": ""}}"#).unwrap();
        assert!(res.ln.0.is_empty());
    }

    #[test]
    fn t_attributed_description() {
        let json_path = path!(*TESTFILES / "text" / "attributed_description.json");
        let json_file = File::open(json_path).unwrap();
        let res: SAttributed = serde_json::from_reader(BufReader::new(json_file)).unwrap();
        insta::assert_debug_snapshot!(res);
    }

    /// Runs that lie outside of the text must neither overflow nor reserve memory for them
    #[test]
    fn t_attributed_invalid_range() {
        let test_json = r#"{
            "ln": {
                "content": "Hello World",
                "styleRuns": [
                    {
                        "startIndex": 6,
                        "length": 18446744073709551615,
                        "italic": true
                    },
                    {
                        "startIndex": 18446744073709551615,
                        "length": 1,
                        "italic": true
                    }
                ]
            }
        }"#;

        let res = serde_json::from_str::<SAttributed>(test_json).unwrap();
        assert_eq!(res.ln.to_string(), "Hello World");
    }

    /// Many runs behind the end of a long text must not reserve its length again and again
    #[test]
    fn t_attributed_runs_after_end() {
        let test_json = r#"{
            "ln": {
                "content": "Hello World",
                "styleRuns": [{ "startIndex": 100, "length": 100, "italic": true }]
            }
        }"#;

        let res = serde_json::from_str::<SAttributed>(test_json).unwrap();
        assert_eq!(res.ln.to_string(), "Hello World");
        let Some(TextComponent::Text { text, .. }) = res.ln.0.last() else {
            panic!("no text: {:?}", res.ln);
        };
        assert_eq!(text.capacity(), 0, "{text:?}");
    }

    /// A link in bold text, and italic text within bold text
    #[test]
    fn t_attributed_overlapping_runs() {
        let test_json = r#"{
            "ln": {
                "content": "bold link both plain",
                "commandRuns": [{
                    "startIndex": 5,
                    "length": 4,
                    "onTap": { "innertubeCommand": { "urlEndpoint": { "url": "https://example.com/" } } }
                }],
                "styleRuns": [
                    { "startIndex": 0, "length": 14, "weightLabel": "FONT_WEIGHT_MEDIUM" },
                    { "startIndex": 10, "length": 4, "italic": true }
                ]
            }
        }"#;
        let res = serde_json::from_str::<SAttributed>(test_json).unwrap();
        let parts = res
            .ln
            .0
            .iter()
            .map(|c| match c {
                TextComponent::Text { text, style } => (text.as_str(), style.bold, style.italic),
                _ => (c.as_str(), false, false),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            parts,
            [
                ("bold ", true, false),
                ("link", false, false),
                (" ", true, false),
                ("both", true, true),
                (" plain", false, false),
            ]
        );
        assert!(matches!(&res.ln.0[1], TextComponent::Web { .. }));
    }

    /// Text next to a link is not changed; only a space trimmed off the link comes back
    #[test]
    fn t_attributed_text_after_link() {
        let link = |start: usize, length: usize| {
            format!(
                r#"{{
                    "startIndex": {start},
                    "length": {length},
                    "onTap": {{ "innertubeCommand": {{ "urlEndpoint": {{ "url": "https://example.com/" }} }} }}
                }}"#
            )
        };
        for (content, links, expect) in [
            ("(link)", vec![link(1, 4)], "(link)"),
            ("see link", vec![link(4, 4)], "see link"),
            ("one, two", vec![link(0, 3)], "one, two"),
            ("#a#b", vec![link(0, 2), link(2, 2)], "#a#b"),
            ("name\u{a0}said", vec![link(0, 5)], "name said"),
        ] {
            let test_json = format!(
                r#"{{"ln":{{"content":"{content}","commandRuns":[{}]}}}}"#,
                links.join(",")
            );
            let res = serde_json::from_str::<SAttributed>(&test_json).unwrap();
            assert_eq!(res.ln.to_string(), expect, "{:?}", res.ln);
        }
    }

    /// The time must not grow with the square of the number of runs (minutes for this text)
    #[test]
    fn t_attributed_many_runs() {
        const RUNS: usize = 100_000;

        let style_runs = (0..RUNS)
            .map(|i| format!(r#"{{"startIndex":{},"length":1,"italic":true}}"#, i * 2))
            .collect::<Vec<_>>()
            .join(",");
        let test_json = format!(
            r#"{{"ln":{{"content":"{}","styleRuns":[{style_runs}]}}}}"#,
            "ab".repeat(RUNS)
        );

        let start = Instant::now();
        let res = serde_json::from_str::<SAttributed>(&test_json).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(res.ln.0.len(), RUNS * 2);
        assert!(elapsed < Duration::from_secs(20), "took {elapsed:?}");
    }

    #[test]
    fn styled_comment() {
        let json_path = path!(*TESTFILES / "text" / "styled_comment.json");
        let json_file = File::open(json_path).unwrap();
        let res: SAttributed = serde_json::from_reader(BufReader::new(json_file)).unwrap();
        insta::assert_debug_snapshot!(res);
    }

    #[test]
    fn split_text_cmp() {
        let text = TextComponents(vec![
            TextComponent::new("Hello"),
            TextComponent::new(" World"),
            TextComponent::new(util::DOT_SEPARATOR),
            TextComponent::new("T2"),
            TextComponent::new(util::DOT_SEPARATOR),
            TextComponent::new("T3"),
        ]);

        let split = text.split(util::DOT_SEPARATOR);
        insta::assert_debug_snapshot!(split);
    }
}
