use serde::Deserialize;
use serde_with::rust::deserialize_ignore_any;
use serde_with::{serde_as, VecSkipError};

use crate::serializer::text::Text;
use crate::serializer::MapResult;

use super::music_item::{ListMusicItem, MusicCardShelf, MusicShelf};
use super::{ContentsRenderer, ContentsRendererLogged, SectionListLogged, Tab};

/// Response model for YouTube Music search
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MusicSearch {
    pub contents: Contents,
}

/// Response model for YouTube Music search suggestion
#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MusicSearchSuggestion {
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub contents: Vec<SearchSuggestionsSection>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Contents {
    pub tabbed_search_results_renderer: ContentsRenderer<Tab<SectionListLogged<ItemSection>>>,
}

#[expect(
    clippy::enum_variant_names,
    reason = "the variants are named after YouTube's renderers"
)]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ItemSection {
    MusicShelfRenderer(MusicShelf),
    MusicCardShelfRenderer(MusicCardShelf),
    ItemSectionRenderer {
        contents: MapResult<Vec<ItemSectionItem>>,
    },
    #[serde(other, deserialize_with = "deserialize_ignore_any")]
    None,
}

/// Item of a section that is not a shelf. On the main search page of
/// 2026-12-27 each result has a section of its own.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ItemSectionItem {
    ShowingResultsForRenderer(ShowingResultsForRenderer),
    MusicResponsiveListItemRenderer(Box<ListMusicItem>),
    #[serde(other, deserialize_with = "deserialize_ignore_any")]
    None,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShowingResultsForRenderer {
    #[serde_as(as = "Text")]
    pub corrected_query: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchSuggestionsSection {
    pub search_suggestions_section_renderer: ContentsRendererLogged<SearchSuggestionItem>,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SearchSuggestionItem {
    SearchSuggestionRenderer {
        #[serde_as(as = "Text")]
        suggestion: String,
    },
    MusicResponsiveListItemRenderer(Box<ListMusicItem>),
    #[serde(other, deserialize_with = "deserialize_ignore_any")]
    None,
}
