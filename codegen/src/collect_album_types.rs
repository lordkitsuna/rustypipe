use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use path_macro::path;
use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use rustypipe::model::AlbumType;
use rustypipe::param::{Language, LANGUAGES};
use serde::{Deserialize, Serialize};
use serde_with::rust::deserialize_ignore_any;

use crate::model::{ContentsRenderer, QBrowse, SectionList, Tab, TextRuns};
use crate::util::{self, DICT_DIR};

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum AlbumTypeX {
    Album,
    Ep,
    Single,
    Audiobook,
    Show,
    AlbumRow,
    SingleRow,
}

/// Collect the names of the album types in every language
/// and write them to `testfiles/dict/album_type_samples.json`.
pub async fn collect_album_types(concurrency: usize) -> Result<()> {
    let json_path = path!(*DICT_DIR / "album_type_samples.json");

    let album_types = [
        (AlbumTypeX::Album, "MPREb_nlBWQROfvjo"),
        (AlbumTypeX::Single, "MPREb_bHfHGoy7vuv"),
        (AlbumTypeX::Ep, "MPREb_u1I69lSAe5v"),
        (AlbumTypeX::Audiobook, "MPREb_gaoNzsQHedo"),
        (AlbumTypeX::Show, "MPREb_cwzk8EUwypZ"),
    ];

    let rp = RustyPipe::new();

    let collected_album_types = stream::iter(LANGUAGES)
        .map(|lang| {
            let rp = rp.clone();
            async move {
                let query = rp.query().lang(lang);
                let mut data: BTreeMap<AlbumTypeX, String> = BTreeMap::new();

                for (album_type, id) in album_types {
                    let atype_txt = get_album_type(&query, id)
                        .await
                        .with_context(|| format!("{lang}-{album_type:?}"))?;
                    println!("collected {}-{:?} ({})", lang, album_type, atype_txt);
                    data.insert(album_type, atype_txt);
                }

                let (albums_txt, singles_txt) = get_album_groups(&query)
                    .await
                    .with_context(|| format!("{lang}: artist page"))?;
                println!(
                    "collected {}-{:?} ({})",
                    lang,
                    AlbumTypeX::AlbumRow,
                    albums_txt
                );
                println!(
                    "collected {}-{:?} ({})",
                    lang,
                    AlbumTypeX::SingleRow,
                    singles_txt
                );
                data.insert(AlbumTypeX::AlbumRow, albums_txt);
                data.insert(AlbumTypeX::SingleRow, singles_txt);

                anyhow::Ok((lang, data))
            }
        })
        .buffer_unordered(concurrency)
        .try_collect::<BTreeMap<_, _>>()
        .await?;

    util::write_json(&json_path, &collected_album_types)
}

/// Write the names collected by `collect-album-types` to `dictionary.json`
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "album_type_samples.json");
    let collected: BTreeMap<Language, BTreeMap<String, String>> = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let mut e_langs = dict_entry.equivalent.clone();
        e_langs.push(lang);

        for lang in &e_langs {
            for (case, text) in util::get_sample(&collected, lang)? {
                // `album_row` and `single_row` are other texts for the same types
                let type_name = case.split_once('_').map_or(case.as_str(), |(name, _)| name);
                let album_type = serde_plain::from_str::<AlbumType>(type_name)
                    .with_context(|| format!("unknown album type `{type_name}`"))?;
                dict_entry
                    .album_types
                    .insert(text.to_lowercase().trim().to_owned(), album_type);
            }
        }
    }

    util::write_dict(dict)
}

#[derive(Debug, Deserialize)]
struct AlbumData {
    contents: AlbumContents,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumContents {
    two_column_browse_results_renderer: ContentsRenderer<Tab<SectionList<AlbumHeader>>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumHeader {
    music_responsive_header_renderer: HeaderRenderer,
}

#[derive(Debug, Deserialize)]
struct HeaderRenderer {
    subtitle: TextRuns,
}

async fn get_album_type(query: &RustyPipeQuery, id: &str) -> Result<String> {
    let body = QBrowse {
        browse_id: id,
        params: None,
    };
    let response_txt = query
        .raw(ClientType::DesktopMusic, "browse", &body)
        .await?;
    let album = serde_json::from_str::<AlbumData>(&response_txt)?;

    album
        .contents
        .two_column_browse_results_renderer
        .contents
        .into_iter()
        .next()
        .context("no tab")?
        .tab_renderer
        .content
        .section_list_renderer
        .contents
        .into_iter()
        .next()
        .context("no album header")?
        .music_responsive_header_renderer
        .subtitle
        .into_first_text()
        .context("empty subtitle")
}

/// Get the titles of the first two sections of an artist page (albums and singles)
async fn get_album_groups(query: &RustyPipeQuery) -> Result<(String, String)> {
    let body = QBrowse {
        browse_id: "UCOR4_bSVIXPsGa4BbCSt60Q",
        params: None,
    };
    let response_txt = query
        .clone()
        .visitor_data("CgtwbzJZcS1XZWc1QSjM2JG8BjIKCgJERRIEEgAgCw%3D%3D")
        .raw(ClientType::DesktopMusic, "browse", &body)
        .await?;
    let artist = serde_json::from_str::<ArtistData>(&response_txt)?;

    let sections = artist
        .contents
        .single_column_browse_results_renderer
        .contents
        .into_iter()
        .next()
        .context("no tab")?
        .tab_renderer
        .content
        .section_list_renderer
        .contents;
    let mut titles = sections
        .into_iter()
        .filter_map(|s| match s {
            ItemSection::MusicCarouselShelfRenderer(shelf) => shelf.header,
            ItemSection::None => None,
        })
        .map(|h| {
            h.music_carousel_shelf_basic_header_renderer
                .title
                .into_first_text()
        });

    let (Some(albums), Some(singles)) = (titles.next().flatten(), titles.next().flatten()) else {
        bail!("fewer than two sections with a title");
    };
    Ok((albums, singles))
}

#[derive(Debug, Deserialize)]
struct ArtistData {
    contents: ArtistDataContents,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArtistDataContents {
    single_column_browse_results_renderer: ContentsRenderer<Tab<SectionList<ItemSection>>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ItemSection {
    MusicCarouselShelfRenderer(MusicCarouselShelf),
    #[serde(other, deserialize_with = "deserialize_ignore_any")]
    None,
}

#[derive(Debug, Deserialize)]
struct MusicCarouselShelf {
    header: Option<MusicCarouselShelfHeader>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MusicCarouselShelfHeader {
    music_carousel_shelf_basic_header_renderer: MusicCarouselShelfHeaderRenderer,
}

#[derive(Debug, Deserialize)]
struct MusicCarouselShelfHeaderRenderer {
    title: TextRuns,
}
