use std::collections::BTreeMap;

use anyhow::{ensure, Context, Result};
use path_macro::path;
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::param::{Language, LANGUAGES};
use serde::Deserialize;
use serde_with::rust::deserialize_ignore_any;

use crate::model::{QBrowse, SectionList, TextRuns};
use crate::util::{self, DICT_DIR};

/// Collect the title of the "Other versions" shelf on album pages in every language
pub async fn collect_album_versions_titles() -> Result<()> {
    let json_path = path!(*DICT_DIR / "other_versions_titles.json");
    let mut res = BTreeMap::new();

    let rp = RustyPipe::new();

    for lang in LANGUAGES {
        let query = QBrowse {
            browse_id: "MPREb_nlBWQROfvjo",
            params: None,
        };
        let raw_resp = rp
            .query()
            .lang(lang)
            .raw(ClientType::DesktopMusic, "browse", &query)
            .await?;
        let data = serde_json::from_str::<AlbumData>(&raw_resp)
            .with_context(|| format!("{lang}: unexpected album page"))?;
        let title = data
            .contents
            .two_column_browse_results_renderer
            .secondary_contents
            .section_list_renderer
            .contents
            .into_iter()
            .find_map(|x| match x {
                ItemSection::MusicCarouselShelfRenderer(music_carousel_shelf) => {
                    Some(music_carousel_shelf)
                }
                ItemSection::None => None,
            })
            .with_context(|| format!("{lang}: no other versions"))?
            .header
            .with_context(|| format!("{lang}: other versions without header"))?
            .music_carousel_shelf_basic_header_renderer
            .title
            .into_first_text()
            .with_context(|| format!("{lang}: empty title"))?;
        println!("{lang}: {title}");
        res.insert(lang, title);
    }

    util::write_json(&json_path, &res)
}

/// Write the titles collected by `collect-album-versions-titles` to `dictionary.json`
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "other_versions_titles.json");
    let collected: BTreeMap<Language, String> = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let e = util::get_sample(&collected, &lang)?;
        ensure!(
            e == e.trim(),
            "{lang}: title `{e}` has surrounding whitespace"
        );
        dict_entry.album_versions_title = e.to_owned();

        for lang in &dict_entry.equivalent {
            let ee = util::get_sample(&collected, lang)?;
            ensure!(ee == e, "equivalent lang conflict, lang: {lang}");
        }
    }

    util::write_dict(dict)
}

#[derive(Debug, Deserialize)]
struct AlbumData {
    contents: AlbumDataContents,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumDataContents {
    two_column_browse_results_renderer: X1,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct X1 {
    secondary_contents: SectionList<ItemSection>,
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
