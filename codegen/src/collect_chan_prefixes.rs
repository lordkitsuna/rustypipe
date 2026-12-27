use std::collections::BTreeMap;

use anyhow::{ensure, Context, Result};
use path_macro::path;
use rustypipe::client::RustyPipe;
use rustypipe::param::{Language, LANGUAGES};
use serde::{Deserialize, Serialize};

use crate::util::{self, DICT_DIR};

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    prefix: String,
    suffix: String,
}

/// Collect the text around the channel name on playlist pages in every language
pub async fn collect_chan_prefixes() -> Result<()> {
    let cname = "kiernanchrisman";
    let json_path = path!(*DICT_DIR / "chan_prefixes.json");
    let mut res = BTreeMap::new();

    let rp = RustyPipe::new();

    for lang in LANGUAGES {
        let playlist = rp
            .query()
            .lang(lang)
            .playlist("PLZN_exA7d4RVmCQrG5VlWIjMOkMFZVVOc")
            .await?;
        let name = playlist
            .channel
            .with_context(|| format!("{lang}: playlist has no channel"))?
            .name;
        let (prefix, suffix) = name
            .split_once(cname)
            .with_context(|| format!("{lang}: `{name}` does not contain `{cname}`"))?;

        res.insert(
            lang,
            Entry {
                prefix: prefix.to_owned(),
                suffix: suffix.to_owned(),
            },
        );
    }

    util::write_json(&json_path, &res)
}

/// Write the texts collected by `collect-chan-prefixes` to `dictionary.json`
pub fn write_samples_to_dict() -> Result<()> {
    let json_path = path!(*DICT_DIR / "chan_prefixes.json");
    let collected: BTreeMap<Language, Entry> = util::read_json(&json_path)?;
    let mut dict = util::read_dict()?;
    let langs = dict.keys().copied().collect::<Vec<_>>();

    for lang in langs {
        let dict_entry = dict.entry(lang).or_default();

        let e = util::get_sample(&collected, &lang)?;
        dict_entry.chan_prefix = e.prefix.trim().to_owned();
        dict_entry.chan_suffix = e.suffix.trim().to_owned();

        for lang in &dict_entry.equivalent {
            let ee = util::get_sample(&collected, lang)?;
            ensure!(
                ee.prefix == e.prefix && ee.suffix == e.suffix,
                "equivalent lang conflict, lang: {lang}"
            );
        }
    }

    util::write_dict(dict)
}
