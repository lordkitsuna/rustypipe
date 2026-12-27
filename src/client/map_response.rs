//! Mapping of YouTube's answers to RustyPipe's models

use time::UtcOffset;

use crate::deobfuscate::DeobfData;
use crate::error::ExtractionError;
use crate::model::ArtistId;
use crate::param::Language;
use crate::serializer::MapResult;

use super::{ClientType, PoToken, WebPage};

/// Additional data needed for mapping YouTube responses
pub(super) struct MapRespCtx<'a> {
    pub(super) id: &'a str,
    pub(super) lang: Language,
    pub(super) utc_offset: UtcOffset,
    pub(super) deobf: Option<&'a DeobfData>,
    pub(super) visitor_data: Option<&'a str>,
    pub(super) client_type: ClientType,
    pub(super) artist: Option<ArtistId>,
    pub(super) authenticated: bool,
    pub(super) session_po_token: Option<PoToken>,
}

/// Options to give to the mapper when making requests;
/// used to construct the [`MapRespCtx`]
#[derive(Default)]
pub(super) struct MapRespOptions<'a> {
    pub(super) visitor_data: Option<&'a str>,
    pub(super) deobf: Option<&'a DeobfData>,
    pub(super) artist: Option<ArtistId>,
    pub(super) unlocalized: bool,
    pub(super) session_po_token: Option<PoToken>,
    pub(super) page: WebPage<'a>,
}

#[allow(clippy::needless_lifetimes)]
impl<'a> MapRespCtx<'a> {
    /// Create a [`MapRespCtx`] for testing
    #[cfg(test)]
    pub(super) fn test(id: &'a str) -> Self {
        Self {
            id,
            lang: Language::En,
            utc_offset: UtcOffset::UTC,
            deobf: None,
            visitor_data: None,
            client_type: ClientType::Desktop,
            artist: None,
            authenticated: false,
            session_po_token: None,
        }
    }
}

/// Implement this for YouTube API response structs that need to be mapped to
/// RustyPipe models.
pub(super) trait MapResponse<T> {
    /// Map the YouTube API response structs to a RustyPipe model.
    ///
    /// Returns an error if crucial data required for the model could not be extracted.
    ///
    /// Returns a `MapResult` with warnings if there were issues with the deserializing/mapping,
    /// but the resulting data is still usable.
    ///
    /// # Parameters
    /// - `id`: The ID of the requested entity (Video ID, Channel ID, ...). If possible, assert
    ///   that the returned entity matches this ID and return an error instead.
    /// - `lang`: Language of the request. Used for mapping localized information like dates.
    /// - `deobf`: Deobfuscator (if passed to the `execute_request_deobf` method)
    /// - `visitor_data`: Visitor data option of the client
    fn map_response(self, ctx: &MapRespCtx<'_>) -> Result<MapResult<T>, ExtractionError>;
}
