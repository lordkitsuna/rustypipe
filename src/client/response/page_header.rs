//! Page headers and the metadata rows they share with lockups

use serde::Deserialize;
use serde_with::{serde_as, VecSkipError};

use crate::serializer::text::{AttributedText, TextComponent};

use super::TextComponentBox;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageHeaderRendererContent<T> {
    pub page_header_view_model: T,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhMetadataView {
    pub content_metadata_view_model: PhMetadataView2,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhMetadataView2 {
    #[serde_as(as = "VecSkipError<_>")]
    pub metadata_rows: Vec<PhMetadataRow>,
}

impl PhMetadataView2 {
    /// The rows that have text, without those that only have badges
    pub fn into_text_rows(self) -> Vec<PhMetadataRow> {
        let mut rows = self.metadata_rows;
        rows.retain(|row| !row.metadata_parts.is_empty());
        rows
    }
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhMetadataRow {
    /// Empty if the row has only badges
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub metadata_parts: Vec<MetadataPart>,
    /// Badges of the row (members-only, ...)
    #[serde(default)]
    #[serde_as(as = "VecSkipError<_>")]
    pub badges: Vec<RowBadge>,
}

/// One badge of a lockup metadata row
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowBadge {
    pub badge_view_model: RowBadgeViewModel,
}

/// The style of a row badge, e.g. `BADGE_MEMBERS_ONLY`
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowBadgeViewModel {
    #[serde(default)]
    pub badge_style: String,
}

#[serde_as]
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum MetadataPart {
    Text {
        #[serde_as(as = "AttributedText")]
        text: TextComponent,
    },
    #[serde(rename_all = "camelCase")]
    AvatarStack { avatar_stack: AvatarStackInner },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvatarStackInner {
    pub avatar_stack_view_model: TextComponentBox,
}

impl MetadataPart {
    pub fn into_text_component(self) -> TextComponent {
        match self {
            MetadataPart::Text { text } => text,
            MetadataPart::AvatarStack { avatar_stack } => avatar_stack.avatar_stack_view_model.text,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            MetadataPart::Text { text } => text.as_str(),
            MetadataPart::AvatarStack { avatar_stack } => {
                avatar_stack.avatar_stack_view_model.text.as_str()
            }
        }
    }
}
