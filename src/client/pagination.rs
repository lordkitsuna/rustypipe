use std::fmt::Debug;

use crate::error::{Error, ExtractionError};
use crate::model::paginator::{ContinuationEndpoint, Paginator};
use crate::model::traits::FromYtItem;
use crate::model::{Comment, MusicItem, YouTubeItem};
use crate::serializer::MapResult;

#[cfg(feature = "userdata")]
use crate::model::{HistoryItem, TrackItem, VideoItem};

use super::response::music_item::{map_queue_item, MusicListMapper, PlaylistPanelVideo};
use super::response::YouTubeListItem;
#[cfg(feature = "userdata")]
use super::userdata::map_history_items;
use super::{
    response, ClientType, MapRespCtx, MapRespOptions, MapResponse, QContinuation, RustyPipeQuery,
};

impl RustyPipeQuery {
    /// Get more YouTube items from the given continuation token and endpoint
    #[tracing::instrument(skip(self, ctoken, visitor_data), level = "error")]
    pub async fn continuation<T: FromYtItem, S: AsRef<str> + Debug>(
        &self,
        ctoken: S,
        endpoint: ContinuationEndpoint,
        visitor_data: Option<&str>,
    ) -> Result<Paginator<T>, Error> {
        let ctoken = ctoken.as_ref();
        if endpoint.is_music() {
            let request_body = QContinuation {
                continuation: ctoken,
            };

            let p = self
                .execute_request_ctx::<response::MusicContinuation, Paginator<MusicItem>, _>(
                    ClientType::DesktopMusic,
                    "music_continuation",
                    // The token is a secret, and the ID goes into logs and errors
                    "",
                    endpoint.as_str(),
                    &request_body,
                    MapRespOptions {
                        visitor_data,
                        ..Default::default()
                    },
                )
                .await?;

            Ok(map_ytm_paginator(p, endpoint))
        } else {
            let request_body = QContinuation {
                continuation: ctoken,
            };

            let p = self
                .execute_request_ctx::<response::Continuation, Paginator<YouTubeItem>, _>(
                    ClientType::Desktop,
                    "continuation",
                    // The token is a secret, and the ID goes into logs and errors
                    "",
                    endpoint.as_str(),
                    &request_body,
                    MapRespOptions {
                        visitor_data,
                        ..Default::default()
                    },
                )
                .await?;

            Ok(map_yt_paginator(p, endpoint))
        }
    }
}

fn map_yt_paginator<T: FromYtItem>(
    p: Paginator<YouTubeItem>,
    endpoint: ContinuationEndpoint,
) -> Paginator<T> {
    Paginator::new_ext(
        p.count,
        p.items.into_iter().filter_map(T::from_yt_item).collect(),
        p.ctoken,
        p.visitor_data,
        endpoint,
        p.authenticated,
    )
}

fn map_ytm_paginator<T: FromYtItem>(
    p: Paginator<MusicItem>,
    endpoint: ContinuationEndpoint,
) -> Paginator<T> {
    Paginator::new_ext(
        p.count,
        p.items.into_iter().filter_map(T::from_ytm_item).collect(),
        p.ctoken,
        p.visitor_data,
        endpoint,
        p.authenticated,
    )
}

fn continuation_items(response: response::Continuation) -> MapResult<Vec<YouTubeListItem>> {
    let actions = response.on_response_received_actions.unwrap_or_default();
    let mut res: MapResult<Vec<YouTubeListItem>> = MapResult::default();

    if actions.c.is_empty() {
        if let Some(contents) = response.continuation_contents {
            return contents.rich_grid_continuation.contents;
        }
        // Without any action the list has ended, also if there is only one for ads
        if actions
            .warnings
            .iter()
            .any(|action| !action.contains("adsControlFlowOpportunityReceivedCommand"))
        {
            res.warnings
                .push("unknown action instead of continuation items".to_owned());
        }
    }
    for action in actions.c {
        let mut items = action.append_continuation_items_action.continuation_items;
        res.c.append(&mut items.c);
        res.warnings.append(&mut items.warnings);
    }
    res
}

impl MapResponse<Paginator<YouTubeItem>> for response::Continuation {
    fn map_response(
        self,
        ctx: &MapRespCtx<'_>,
    ) -> Result<MapResult<Paginator<YouTubeItem>>, ExtractionError> {
        let estimated_results = self.estimated_results;
        let items = continuation_items(self);

        let mut mapper = response::YouTubeListMapper::<YouTubeItem>::new(ctx.lang);
        mapper.map_response(items);

        Ok(MapResult {
            c: Paginator::new_ext(
                estimated_results,
                mapper.items,
                mapper.ctoken,
                ctx.visitor_data.map(str::to_owned),
                ContinuationEndpoint::Browse,
                ctx.authenticated,
            ),
            warnings: mapper.warnings,
        })
    }
}

impl MapResponse<Paginator<MusicItem>> for response::MusicContinuation {
    fn map_response(
        self,
        ctx: &MapRespCtx<'_>,
    ) -> Result<MapResult<Paginator<MusicItem>>, ExtractionError> {
        let mut mapper = if let Some(artist) = &ctx.artist {
            MusicListMapper::with_artist(ctx.lang, artist.clone())
        } else {
            MusicListMapper::new(ctx.lang)
        };
        let mut continuations = Vec::new();

        match self.continuation_contents {
            Some(response::music_item::ContinuationContents::MusicShelfContinuation(mut shelf)) => {
                mapper.map_response(shelf.contents);
                continuations.append(&mut shelf.continuations);
            }
            Some(response::music_item::ContinuationContents::SectionListContinuation(mut list)) => {
                mapper.add_warnings(&mut list.contents.warnings);
                for c in list.contents.c {
                    match c {
                        response::music_item::ItemSection::MusicShelfRenderer(mut shelf) => {
                            mapper.map_response(shelf.contents);
                            continuations.append(&mut shelf.continuations);
                        }
                        response::music_item::ItemSection::MusicCarouselShelfRenderer(shelf) => {
                            mapper.map_response(shelf.contents);
                        }
                        response::music_item::ItemSection::GridRenderer(mut grid) => {
                            mapper.map_response(grid.items);
                            continuations.append(&mut grid.continuations);
                        }
                        response::music_item::ItemSection::None => {}
                    }
                }
                continuations.append(&mut list.continuations);
            }
            Some(response::music_item::ContinuationContents::PlaylistPanelContinuation(
                mut panel,
            )) => {
                continuations.append(&mut panel.continuations);
                mapper.add_warnings(&mut panel.contents.warnings);
                for item in panel.contents.c {
                    if let PlaylistPanelVideo::PlaylistPanelVideoRenderer(item) = item {
                        let mut track = map_queue_item(item, ctx.lang);
                        mapper.add_item(MusicItem::Track(track.c));
                        mapper.add_warnings(&mut track.warnings);
                    }
                }
            }
            Some(response::music_item::ContinuationContents::GridContinuation(mut grid)) => {
                mapper.map_response(grid.items);
                continuations.append(&mut grid.continuations);
            }
            None => {}
        }

        for a in self.on_response_received_actions {
            mapper.map_response(a.append_continuation_items_action.continuation_items);
        }

        let ctoken = mapper.ctoken.clone().or_else(|| {
            continuations
                .into_iter()
                .next()
                .map(|cont| cont.next_continuation_data.continuation)
        });
        let map_res = mapper.items();

        Ok(MapResult {
            c: Paginator::new_ext(
                None,
                map_res.c,
                ctoken,
                ctx.visitor_data.map(str::to_owned),
                ContinuationEndpoint::MusicBrowse,
                ctx.authenticated,
            ),
            warnings: map_res.warnings,
        })
    }
}

#[cfg(feature = "userdata")]
impl MapResponse<Paginator<HistoryItem<VideoItem>>> for response::Continuation {
    fn map_response(
        self,
        ctx: &MapRespCtx<'_>,
    ) -> Result<MapResult<Paginator<HistoryItem<VideoItem>>>, ExtractionError> {
        let (map_res, ctoken) = map_history_items(continuation_items(self), ctx);

        Ok(MapResult {
            c: Paginator::new_ext(
                None,
                map_res.c,
                ctoken,
                ctx.visitor_data.map(str::to_owned),
                ContinuationEndpoint::Browse,
                ctx.authenticated,
            ),
            warnings: map_res.warnings,
        })
    }
}

#[cfg(feature = "userdata")]
impl MapResponse<Paginator<HistoryItem<TrackItem>>> for response::MusicContinuation {
    fn map_response(
        self,
        ctx: &MapRespCtx<'_>,
    ) -> Result<MapResult<Paginator<HistoryItem<TrackItem>>>, ExtractionError> {
        let mut map_res = MapResult::default();
        let mut continuations = Vec::new();

        let mut map_shelf = |shelf: response::music_item::MusicShelf| {
            let mut mapper = MusicListMapper::new(ctx.lang);
            mapper.map_response(shelf.contents);
            mapper.conv_history_items(shelf.title, ctx.utc_offset, &mut map_res);
            continuations.extend(shelf.continuations);
        };

        match self.continuation_contents {
            Some(response::music_item::ContinuationContents::MusicShelfContinuation(shelf)) => {
                map_shelf(shelf);
            }
            Some(response::music_item::ContinuationContents::SectionListContinuation(list)) => {
                for c in list.contents.c {
                    if let response::music_item::ItemSection::MusicShelfRenderer(shelf) = c {
                        map_shelf(shelf);
                    }
                }
                continuations.extend(list.continuations);
                map_res.warnings.extend(list.contents.warnings);
            }
            _ => {}
        }

        let ctoken = continuations
            .into_iter()
            .next()
            .map(|cont| cont.next_continuation_data.continuation);

        Ok(MapResult {
            c: Paginator::new_ext(
                None,
                map_res.c,
                ctoken,
                ctx.visitor_data.map(str::to_owned),
                ContinuationEndpoint::MusicBrowse,
                ctx.authenticated,
            ),
            warnings: map_res.warnings,
        })
    }
}

impl<T: FromYtItem> Paginator<T> {
    /// Get the next page from the paginator (or `None` if the paginator is exhausted)
    pub async fn next<Q: AsRef<RustyPipeQuery>>(&self, query: Q) -> Result<Option<Self>, Error> {
        Ok(match &self.ctoken {
            Some(ctoken) => {
                let q = if self.authenticated {
                    &query.as_ref().clone().authenticated()
                } else {
                    query.as_ref()
                };

                Some(
                    q.continuation(ctoken, self.endpoint, self.visitor_data.as_deref())
                        .await?,
                )
            }
            _ => None,
        })
    }
}

impl Paginator<Comment> {
    /// Get the next page from the paginator (or `None` if the paginator is exhausted)
    pub async fn next<Q: AsRef<RustyPipeQuery>>(&self, query: Q) -> Result<Option<Self>, Error> {
        Ok(match &self.ctoken {
            Some(ctoken) => {
                let q = if self.authenticated {
                    &query.as_ref().clone().authenticated()
                } else {
                    query.as_ref()
                };

                Some(
                    q.video_comments(ctoken, self.visitor_data.as_deref())
                        .await?,
                )
            }
            _ => None,
        })
    }
}

#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
impl Paginator<HistoryItem<VideoItem>> {
    /// Get the next page from the paginator (or `None` if the paginator is exhausted)
    pub async fn next<Q: AsRef<RustyPipeQuery>>(&self, query: Q) -> Result<Option<Self>, Error> {
        Ok(match &self.ctoken {
            Some(ctoken) => Some(
                query
                    .as_ref()
                    .history_continuation(ctoken, self.visitor_data.as_deref())
                    .await?,
            ),
            _ => None,
        })
    }
}

#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
impl Paginator<HistoryItem<TrackItem>> {
    /// Get the next page from the paginator (or `None` if the paginator is exhausted)
    pub async fn next<Q: AsRef<RustyPipeQuery>>(&self, query: Q) -> Result<Option<Self>, Error> {
        Ok(match &self.ctoken {
            Some(ctoken) => Some(
                query
                    .as_ref()
                    .music_history_continuation(ctoken, self.visitor_data.as_deref())
                    .await?,
            ),
            _ => None,
        })
    }
}

/// The token to go on with after a page
///
/// An empty page that names its own token again would be fetched for ever, so
/// it ends the list.
pub(super) fn following_ctoken(
    current: Option<&str>,
    following: Option<String>,
    page_is_empty: bool,
) -> Option<String> {
    following.filter(|token| !(page_is_empty && current == Some(token.as_str())))
}

/// Pages without items that may follow each other before a list is given up
const MAX_EMPTY_PAGES: u32 = 50;

/// Counts the pages in a row that brought no items
///
/// An answer can name a new token each time, so [`following_ctoken`] alone does
/// not end every list.
#[derive(Default)]
pub(super) struct EmptyPages(u32);

impl EmptyPages {
    /// Take note of a page. Returns false if the list is not worth going on with.
    pub(super) fn go_on_after(&mut self, page_is_empty: bool) -> bool {
        self.0 = if page_is_empty { self.0 + 1 } else { 0 };
        self.0 < MAX_EMPTY_PAGES
    }
}

/// Implement the methods that repeat `next` for one of its implementations
macro_rules! paginator {
    ($entity_type:ty $(, $generic:ident: $bound:ident)?) => {
        impl$(<$generic: $bound>)? Paginator<$entity_type> {
            /// Extend the items of the paginator by the next page
            ///
            /// Returns false if the paginator is exhausted.
            pub async fn extend<Q: AsRef<RustyPipeQuery>>(
                &mut self,
                query: Q,
            ) -> Result<bool, Error> {
                match self.next(query).await {
                    Ok(Some(paginator)) => {
                        let mut items = paginator.items;
                        self.ctoken = following_ctoken(
                            self.ctoken.as_deref(),
                            paginator.ctoken,
                            items.is_empty(),
                        );
                        self.items.append(&mut items);
                        if paginator.visitor_data.is_some() {
                            self.visitor_data = paginator.visitor_data;
                        }
                        Ok(true)
                    }
                    Ok(None) => Ok(false),
                    Err(e) => Err(e),
                }
            }

            /// Extend the items of the paginator by the given amount of pages
            /// or until the paginator is exhausted.
            pub async fn extend_pages<Q: AsRef<RustyPipeQuery>>(
                &mut self,
                query: Q,
                n_pages: usize,
            ) -> Result<(), Error> {
                let query = query.as_ref();
                for _ in 0..n_pages {
                    match self.extend(query).await {
                        Ok(false) => break,
                        Err(e) => return Err(e),
                        _ => {}
                    }
                }
                Ok(())
            }

            /// Extend the items of the paginator until the given amount of items
            /// is reached or the paginator is exhausted.
            ///
            /// Also stops after many pages in a row without items.
            pub async fn extend_limit<Q: AsRef<RustyPipeQuery>>(
                &mut self,
                query: Q,
                n_items: usize,
            ) -> Result<(), Error> {
                let query = query.as_ref();
                let mut empty_pages = EmptyPages::default();
                while self.items.len() < n_items {
                    let n_before = self.items.len();
                    if !self.extend(query).await?
                        || !empty_pages.go_on_after(self.items.len() == n_before)
                    {
                        break;
                    }
                }
                Ok(())
            }

            /// Extend the items of the paginator until the paginator is exhausted.
            ///
            /// Also stops after many pages in a row without items.
            pub async fn extend_all<Q: AsRef<RustyPipeQuery>>(
                &mut self,
                query: Q,
            ) -> Result<(), Error> {
                let query = query.as_ref();
                let mut empty_pages = EmptyPages::default();
                loop {
                    let n_before = self.items.len();
                    if !self.extend(query).await?
                        || !empty_pages.go_on_after(self.items.len() == n_before)
                    {
                        break;
                    }
                }
                Ok(())
            }
        }
    };
}

paginator!(T, T: FromYtItem);
paginator!(Comment);
#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
paginator!(HistoryItem<VideoItem>);
#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
paginator!(HistoryItem<TrackItem>);

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufReader;
    use std::path::PathBuf;

    use path_macro::path;
    use reqwest::{Client, Proxy};
    use rstest::rstest;
    use tracing_test::traced_test;

    use super::*;
    use crate::client::RustyPipe;
    use crate::model::{
        AlbumItem, ArtistItem, ChannelItem, MusicPlaylistItem, PlaylistItem, TrackItem, VideoItem,
    };
    use crate::util::tests::TESTFILES;

    #[rstest]
    #[case::search("search", path!("search" / "cont.json"))]
    #[case::recommendations("recommendations", path!("video_details" / "recommendations.json"))]
    fn map_continuation_items(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::Continuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), map_res.c, {
            ".items.*.publish_date" => "[date]",
        });
    }

    #[rstest]
    #[case::channel_videos("channel_videos", path!("channel" / "channel_videos_cont.json"))]
    #[case::playlist("playlist", path!("playlist" / "playlist_cont.json"))]
    fn map_continuation_videos(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::Continuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<VideoItem> =
            map_yt_paginator(map_res.c, ContinuationEndpoint::Browse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator, {
            ".items[].publish_date" => "[date]",
        });
    }

    #[rstest]
    #[case::channel_playlists("channel_playlists", path!("channel" / "channel_playlists_cont.json"))]
    fn map_continuation_playlists(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::Continuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<PlaylistItem> =
            map_yt_paginator(map_res.c, ContinuationEndpoint::Browse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    #[rstest]
    #[case::subscriptions("subscriptions", path!("userdata" / "subscriptions.json"))]
    fn map_continuation_channels(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::Continuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<ChannelItem> =
            map_yt_paginator(map_res.c, ContinuationEndpoint::Browse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    #[rstest]
    #[case::playlist_tracks("playlist_tracks", path!("music_playlist" / "playlist_cont.json"))]
    #[case::search_tracks("search_tracks", path!("music_search" / "tracks_cont.json"))]
    #[case::radio_tracks("radio_tracks", path!("music_details" / "radio_cont.json"))]
    #[case::saved_tracks("saved_tracks", path!("music_userdata" / "saved_tracks.json"))]
    fn map_continuation_tracks(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::MusicContinuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<MusicItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<TrackItem> =
            map_ytm_paginator(map_res.c, ContinuationEndpoint::MusicBrowse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    #[rstest]
    #[case::saved_artists("saved_artists", path!("music_userdata" / "saved_artists.json"))]
    fn map_continuation_artists(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::MusicContinuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<MusicItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<ArtistItem> =
            map_ytm_paginator(map_res.c, ContinuationEndpoint::MusicBrowse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    #[rstest]
    #[case::saved_albums("saved_albums", path!("music_userdata" / "saved_albums.json"))]
    fn map_continuation_albums(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::MusicContinuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<MusicItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<AlbumItem> =
            map_ytm_paginator(map_res.c, ContinuationEndpoint::MusicBrowse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    #[rstest]
    #[case::playlist_related("playlist_related", path!("music_playlist" / "playlist_related.json"))]
    #[case::saved_playlists("saved_playlists", path!("music_userdata" / "saved_playlists.json"))]
    fn map_continuation_music_playlists(#[case] name: &str, #[case] path: PathBuf) {
        let json_path = path!(*TESTFILES / path);
        let json_file = File::open(json_path).unwrap();

        let items: response::MusicContinuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<MusicItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let paginator: Paginator<MusicPlaylistItem> =
            map_ytm_paginator(map_res.c, ContinuationEndpoint::MusicBrowse);

        assert!(
            map_res.warnings.is_empty(),
            "deserialization/mapping warnings: {:?}",
            map_res.warnings
        );
        insta::assert_ron_snapshot!(format!("map_{name}"), paginator);
    }

    /// The token of a list with sections is next to them, as on its first page
    #[test]
    fn section_list_goes_on() {
        let page = || -> response::MusicContinuation {
            serde_json::from_value(serde_json::json!({
                "continuationContents": {"sectionListContinuation": {
                    "contents": [
                        {"musicShelfRenderer": {"contents": []}},
                        {"musicShelfRenderer": {"unreadable": true}},
                    ],
                    "continuations": [{"nextContinuationData": {"continuation": "page 3"}}],
                }},
            }))
            .unwrap()
        };
        let items: MapResult<Paginator<MusicItem>> =
            page().map_response(&MapRespCtx::test("")).unwrap();
        assert_eq!(items.c.ctoken.as_deref(), Some("page 3"));
        assert_eq!(items.warnings.len(), 1, "{:?}", items.warnings);

        #[cfg(feature = "userdata")]
        {
            let history: MapResult<Paginator<HistoryItem<TrackItem>>> =
                page().map_response(&MapRespCtx::test("")).unwrap();
            assert_eq!(history.c.ctoken.as_deref(), Some("page 3"));
            assert_eq!(history.warnings.len(), 1, "{:?}", history.warnings);
        }
    }

    /// The number of items of the last page does not include other kinds
    #[test]
    fn count_of_the_last_page() {
        let json_path = path!(*TESTFILES / "channel" / "channel_playlists_cont.json");
        let json_file = File::open(json_path).unwrap();
        let items: response::Continuation =
            serde_json::from_reader(BufReader::new(json_file)).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        let page = Paginator {
            ctoken: None,
            count: Some(30),
            ..map_res.c
        };
        assert_eq!(page.items.len(), 30);

        let videos: Paginator<VideoItem> = map_yt_paginator(page, ContinuationEndpoint::Browse);
        assert!(videos.items.is_empty());
        assert_eq!(videos.count, Some(0));
    }

    /// An answer that cannot be read is not the end of the list
    #[rstest]
    #[case::renamed(r#"[{"renamedItemsAction": {"items": []}}]"#, 1)]
    #[case::only_ads(r#"[{"adsControlFlowOpportunityReceivedCommand": {}}]"#, 0)]
    #[case::next_to_items(
        r#"[{"renamedCommand": {}},
            {"appendContinuationItemsAction": {"continuationItems": []}}]"#,
        0
    )]
    #[case::no_action("null", 0)]
    fn unknown_continuation_action_warns(#[case] actions: &str, #[case] n_warnings: usize) {
        let json = format!(r#"{{"onResponseReceivedActions": {actions}}}"#);
        let items: response::Continuation = serde_json::from_str(&json).unwrap();
        let map_res: MapResult<Paginator<YouTubeItem>> =
            items.map_response(&MapRespCtx::test("")).unwrap();
        assert!(map_res.c.items.is_empty());
        assert_eq!(map_res.warnings.len(), n_warnings);
    }

    /// The proxy refuses every connection, so nothing leaves this machine
    #[tokio::test]
    #[traced_test]
    async fn logs_name_no_continuation_token() {
        let proxy = Proxy::all("http://127.0.0.1:1").unwrap();
        let query = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .n_http_retries(0)
            .build_with_client(Client::builder().proxy(proxy))
            .unwrap()
            .query()
            .visitor_data("visitor");

        for endpoint in [
            ContinuationEndpoint::Browse,
            ContinuationEndpoint::MusicBrowse,
        ] {
            let res = query
                .continuation::<VideoItem, _>("SECRET", endpoint, None)
                .await;
            assert!(res.is_err());
        }
        assert!(query.video_comments("SECRET", None).await.is_err());
        #[cfg(feature = "userdata")]
        {
            assert!(query.history_continuation("SECRET", None).await.is_err());
            assert!(query
                .music_history_continuation("SECRET", None)
                .await
                .is_err());
        }

        assert!(logs_contain("getting continuation()"));
        assert!(!logs_contain("SECRET"));
    }

    /// The visitor of the first page asks for its comments. No other ID is fetched for it.
    #[tokio::test]
    #[traced_test]
    async fn comments_are_requested_with_the_given_visitor() {
        let proxy = Proxy::all("http://127.0.0.1:1").unwrap();
        let query = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .n_http_retries(0)
            .build_with_client(Client::builder().proxy(proxy))
            .unwrap()
            .query();

        assert!(query.video_comments("token", Some("page")).await.is_err());
        assert!(logs_contain("getting video_comments()"));
        assert!(!logs_contain("getting YT visitor data"));
    }

    /// Without a login the request is refused before it is sent
    #[tokio::test]
    async fn comments_of_a_login_are_not_fetched_without_it() {
        let proxy = Proxy::all("http://127.0.0.1:1").unwrap();
        let query = RustyPipe::builder()
            .no_storage()
            .no_reporter()
            .no_botguard()
            .n_http_retries(0)
            .build_with_client(Client::builder().proxy(proxy))
            .unwrap()
            .query()
            .visitor_data("visitor");
        let comments = Paginator::<Comment> {
            ctoken: Some("token".to_owned()),
            authenticated: true,
            ..Paginator::default()
        };
        let err = comments.next(&query).await.unwrap_err();
        assert!(matches!(err, Error::Auth(_)), "{err}");
    }

    #[test]
    fn an_empty_page_that_repeats_its_token_ends_the_list() {
        let same = || Some("a".to_owned());
        assert_eq!(following_ctoken(Some("a"), same(), true), None);
        assert_eq!(following_ctoken(Some("a"), same(), false), same());
        assert_eq!(following_ctoken(Some("b"), same(), true), same());
        assert_eq!(following_ctoken(Some("a"), None, true), None);
    }

    #[test]
    fn many_empty_pages_in_a_row_end_the_list() {
        let mut empty_pages = EmptyPages::default();
        for _ in 1..MAX_EMPTY_PAGES {
            assert!(empty_pages.go_on_after(true));
        }
        // A page with items starts the count again
        assert!(empty_pages.go_on_after(false));
        for _ in 1..MAX_EMPTY_PAGES {
            assert!(empty_pages.go_on_after(true));
        }
        assert!(!empty_pages.go_on_after(true));
    }

    /// A page of the history keeps the warnings of its skipped sections and
    /// finds both forms of the continuation item
    #[cfg(feature = "userdata")]
    #[test]
    fn map_history_continuation() {
        let page: response::Continuation = serde_json::from_str(
            r#"{"onResponseReceivedActions": [{"appendContinuationItemsAction": {
                "continuationItems": [
                    {"itemSectionRenderer": {}},
                    {"continuationItemViewModel": {"continuationCommand": {
                        "innertubeCommand": {"continuationCommand": {"token": "next"}}
                    }}}
                ]
            }}]}"#,
        )
        .unwrap();
        let map_res: MapResult<Paginator<HistoryItem<VideoItem>>> =
            page.map_response(&MapRespCtx::test("")).unwrap();

        assert_eq!(map_res.warnings.len(), 1);
        assert_eq!(map_res.c.ctoken.as_deref(), Some("next"));
    }
}
