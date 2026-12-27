use std::fmt::Debug;

use url::Url;

use crate::error::{Error, ExtractionError};
use crate::model::{ChannelRss, ChannelRssVideo};
use crate::report::{HTTPRequest, Level, Report};
use crate::util;

use super::{response, RustyPipeQuery};

/// The address of a channel's feed. The ID may be anything a caller was given.
fn feed_url(channel_id: &str) -> Result<Url, Error> {
    Url::parse_with_params(
        "https://www.youtube.com/feeds/videos.xml",
        &[("channel_id", channel_id)],
    )
    .map_err(|_| Error::Other("could not build url".into()))
}

impl RustyPipeQuery {
    /// Get the 15 latest videos from the channel's RSS feed
    ///
    /// Example: <https://www.youtube.com/feeds/videos.xml?channel_id=UC2DjFE7Xf11URZqWBigcVOQ>
    ///
    /// Fetching RSS feeds is a lot faster than querying the InnerTube API, so this method is great
    /// for checking a lot of channels or implementing a subscription feed.
    ///
    /// The downside of using the RSS feed is that it does not provide video durations.
    #[tracing::instrument(skip(self), level = "error")]
    pub async fn channel_rss<S: AsRef<str> + Debug>(
        &self,
        channel_id: S,
    ) -> Result<ChannelRss, Error> {
        let channel_id = channel_id.as_ref();
        let url = feed_url(channel_id)?;
        let xml = self
            .client
            .http_request_txt(&self.client.inner.http.get(url.clone()).build()?)
            .await
            .map_err(|e| match e {
                Error::HttpStatus(404, _) => Error::Extraction(ExtractionError::NotFound {
                    id: channel_id.to_owned(),
                    msg: "404".into(),
                }),
                _ => e,
            })?;

        match quick_xml::de::from_str::<response::ChannelRss>(&xml)
            .map_err(|e| ExtractionError::InvalidData(e.to_string().into()))
            .and_then(|feed| feed.map_response(channel_id))
        {
            Ok(res) => Ok(res),
            Err(e) => {
                if let Some(reporter) = &self.client.inner.reporter {
                    let report = Report {
                        info: self.rp_info(),
                        level: Level::ERR,
                        operation: "channel_rss",
                        error: Some(e.to_string()),
                        msgs: Vec::new(),
                        deobf_data: None,
                        http_request: HTTPRequest {
                            url: url.as_str(),
                            method: "GET",
                            status: 200,
                            req_header: None,
                            req_body: None,
                            resp_body: xml,
                        },
                    };

                    reporter.report(&report);
                }
                Err(Error::Extraction(e))
            }
        }
    }
}

impl response::ChannelRss {
    fn map_response(self, id: &str) -> Result<ChannelRss, ExtractionError> {
        let channel_id = [self.channel_id.as_str()]
            .into_iter()
            .chain(self.entry.iter().map(|entry| entry.channel_id.as_str()))
            .find(|id| !id.is_empty())
            .or_else(|| {
                self.author
                    .uri
                    .strip_prefix("https://www.youtube.com/channel/")
                    .filter(|id| util::CHANNEL_ID_REGEX.is_match(id))
            })
            .ok_or(ExtractionError::InvalidData(
                "could not get channel id".into(),
            ))?;
        // As of November 2023, YouTube seems to output channel IDs without the UC prefix
        let channel_id = if channel_id.len() == 22 {
            format!("UC{channel_id}")
        } else {
            channel_id.to_owned()
        };

        if channel_id != id {
            return Err(ExtractionError::WrongResult(format!(
                "got wrong channel id {channel_id}, expected {id}",
            )));
        }

        Ok(ChannelRss {
            id: channel_id,
            name: self.title,
            videos: self
                .entry
                .into_iter()
                .map(|item| ChannelRssVideo {
                    id: item.video_id,
                    name: item.title,
                    description: item.media_group.description,
                    thumbnail: item.media_group.thumbnail.into(),
                    publish_date: item.published,
                    update_date: item.updated,
                    view_count: item.media_group.community.statistics.views,
                    like_count: item.media_group.community.rating.count,
                })
                .collect(),
            create_date: self.create_date,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufReader;

    use super::feed_url;
    use crate::client::response;
    use crate::util::tests::TESTFILES;

    use path_macro::path;
    use rstest::rstest;

    #[rstest]
    #[case::base("base", "UCHnyfMqiRRG1u-2MsSQLbXA")]
    #[case::no_likes("no_likes", "UCdfxp4cUWsWryZOy-o427dw")]
    #[case::no_channel_id("no_channel_id", "UCHnyfMqiRRG1u-2MsSQLbXA")]
    #[case::trimmed_channel_id("trimmed_channel_id", "UCHnyfMqiRRG1u-2MsSQLbXA")]
    fn map_channel_rss(#[case] name: &str, #[case] id: &str) {
        let xml_path = path!(*TESTFILES / "channel_rss" / format!("{}.xml", name));
        let xml_file = File::open(xml_path).unwrap();

        let feed: response::ChannelRss =
            quick_xml::de::from_reader(BufReader::new(xml_file)).unwrap();

        let map_res = feed.map_response(id).unwrap();
        insta::assert_ron_snapshot!(format!("map_channel_rss_{}", name), map_res);
    }

    #[test]
    fn the_channel_id_adds_no_parameters() {
        assert_eq!(
            feed_url("UCHnyfMqiRRG1u-2MsSQLbXA").unwrap().as_str(),
            "https://www.youtube.com/feeds/videos.xml?channel_id=UCHnyfMqiRRG1u-2MsSQLbXA"
        );
        let id = "UC&playlist_id=PL#x";
        let url = feed_url(id).unwrap();
        let params: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        assert_eq!(params, [("channel_id".to_owned(), id.to_owned())]);
        assert_eq!(url.fragment(), None);
    }

    /// A feed without a channel ID of its own takes the ID of its entries
    #[test]
    fn channel_id_from_entries() {
        let xml_path = path!(*TESTFILES / "channel_rss" / "no_channel_id.xml");
        let xml = std::fs::read_to_string(xml_path).unwrap().replace(
            "https://www.youtube.com/channel/",
            "https://www.youtube.com/user/",
        );
        let feed: response::ChannelRss = quick_xml::de::from_str(&xml).unwrap();

        let id = "UCHnyfMqiRRG1u-2MsSQLbXA";
        assert_eq!(feed.map_response(id).unwrap().id, id);
    }
}
