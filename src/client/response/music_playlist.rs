use std::str::FromStr;

use serde::Deserialize;
use serde_with::{serde_as, DefaultOnError, VecSkipError};

use crate::error::ExtractionError;
use crate::serializer::text::{AttributedText, Text, TextComponents};
use crate::util::{self, DOT_SEPARATOR};

use super::music_item::{
    Button, ItemSection, MusicContentsRenderer, MusicItemMenuEntry, MusicMicroformat,
    MusicThumbnailRenderer, TrackBadge,
};
use super::url_endpoint::OnTapWrap;
use super::{ContentsRenderer, SectionList, Tab};

/// Response model for YouTube Music playlists and albums
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MusicPlaylist {
    pub contents: Option<Contents>,
    pub header: Option<Header>,
    #[serde(default)]
    pub microformat: MusicMicroformat,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Contents {
    SingleColumnBrowseResultsRenderer(ContentsRenderer<Tab<PlSectionList>>),
    #[serde(rename_all = "camelCase")]
    TwoColumnBrowseResultsRenderer {
        /// List content
        secondary_contents: PlSectionList,
        /// Header
        #[serde_as(as = "VecSkipError<_>")]
        tabs: Vec<Tab<SectionList<Header>>>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlSectionList {
    /// Includes a continuation token for fetching recommendations
    pub section_list_renderer: MusicContentsRenderer<ItemSection>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Header {
    #[serde(alias = "musicResponsiveHeaderRenderer")]
    pub music_detail_header_renderer: HeaderRenderer,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeaderRenderer {
    #[serde_as(as = "Text")]
    pub title: String,
    /// Content type + Channel/Artist + Year.
    /// Missing on artist_tracks view.
    ///
    /// `"Playlist", " • ", <"Best Music">, " • ", "2022"`
    ///
    /// `"Album", " • ", <"Helene Fischer">, " • ", "2021"`
    #[serde(default)]
    pub subtitle: TextComponents,
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub subtitle_badges: Vec<TrackBadge>,
    /// Playlist/album description. May contain hashtags which are
    /// displayed as search links on the YouTube website.
    pub description: Option<Description>,
    /// Playlist thumbnail / album cover.
    /// Missing on artist_tracks view.
    #[serde(default)]
    pub thumbnail: MusicThumbnailRenderer,
    /// Channel (only on TwoColumnBrowseResultsRenderer)
    pub strapline_text_one: Option<TextComponents>,
    /// Number of tracks + playtime.
    /// Missing on artist_tracks view.
    ///
    /// `"64 songs", " • ", "3 hours, 40 minutes"`
    ///
    /// `"1B views", " • ", "200 songs", " • ", "6+ hours"`
    #[serde(default)]
    #[serde_as(as = "Text")]
    pub second_subtitle: Vec<String>,
    /// Channel (newer data model)
    #[serde(default)]
    #[serde_as(as = "DefaultOnError")]
    pub facepile: Option<AvatarStackViewModelWrap>,
    #[serde(default)]
    #[serde_as(as = "DefaultOnError")]
    pub menu: Option<HeaderMenu>,
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub buttons: Vec<HeaderMenu>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Description {
    #[serde(rename_all = "camelCase")]
    Shelf {
        music_description_shelf_renderer: DescriptionShelf,
    },
    Text(TextComponents),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DescriptionShelf {
    pub description: TextComponents,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeaderMenu {
    pub menu_renderer: HeaderMenuRenderer,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeaderMenuRenderer {
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub top_level_buttons: Vec<Button>,
    #[serde_as(as = "VecSkipError<_>")]
    pub items: Vec<MusicItemMenuEntry>,
}

impl Contents {
    /// Get the header and the content sections from both page layouts
    ///
    /// `page_header` is the header next to the contents. It is used if there is none
    /// in the tab of the two-column layout.
    pub fn into_header_and_sections(
        self,
        page_header: Option<Header>,
    ) -> Result<(Option<Header>, MusicContentsRenderer<ItemSection>), ExtractionError> {
        match self {
            Contents::SingleColumnBrowseResultsRenderer(c) => {
                let tab = c
                    .contents
                    .into_iter()
                    .next()
                    .ok_or(ExtractionError::InvalidData("no content".into()))?;
                Ok((page_header, tab.tab_renderer.content.section_list_renderer))
            }
            Contents::TwoColumnBrowseResultsRenderer {
                secondary_contents,
                tabs,
            } => {
                let tab_header = tabs.into_iter().next().and_then(|t| {
                    t.tab_renderer
                        .content
                        .section_list_renderer
                        .contents
                        .into_iter()
                        .next()
                });
                Ok((
                    tab_header.or(page_header),
                    secondary_contents.section_list_renderer,
                ))
            }
        }
    }
}

impl HeaderRenderer {
    /// Read the number of tracks from the second subtitle
    pub fn track_count<T: FromStr>(&self) -> Option<T> {
        let parts = self
            .second_subtitle
            .split(|p| p == DOT_SEPARATOR)
            .collect::<Vec<_>>();
        // With 3 parts, the first one is the view count
        let count_txt = parts.get(usize::from(parts.len() > 2))?.first()?;
        util::parse_numeric(count_txt).ok()
    }
}

impl From<Description> for TextComponents {
    fn from(value: Description) -> Self {
        match value {
            Description::Text(v) => v,
            Description::Shelf {
                music_description_shelf_renderer,
            } => music_description_shelf_renderer.description,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvatarStackViewModelWrap {
    pub avatar_stack_view_model: AvatarStackViewModel,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvatarStackViewModel {
    // #[serde(default)]
    // pub avatars: Vec<AvatarViewModel>,
    #[serde_as(as = "AttributedText")]
    pub text: String,
    pub renderer_context: AvatarStackRendererContext,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvatarStackRendererContext {
    pub command_context: Option<OnTapWrap>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn track_count() {
        let count = |second_subtitle: &[&str]| {
            let runs = second_subtitle
                .iter()
                .map(|text| json!({ "text": text }))
                .collect::<Vec<_>>();
            let header: HeaderRenderer = serde_json::from_value(json!({
                "title": {"simpleText": "Title"},
                "secondSubtitle": {"runs": runs},
            }))
            .unwrap();
            header.track_count::<u16>()
        };

        assert_eq!(count(&["64 songs", " • ", "3 hours"]), Some(64));
        assert_eq!(
            count(&["1B views", " • ", "200 songs", " • ", "6+ hours"]),
            Some(200)
        );
        assert_eq!(count(&[]), None);
        assert_eq!(count(&[" • ", "3 hours"]), None);
    }

    #[test]
    fn track_count_without_subtitle() {
        let header: HeaderRenderer =
            serde_json::from_value(json!({"title": {"simpleText": "Title"}})).unwrap();
        assert_eq!(header.track_count::<u16>(), None);
    }
}
