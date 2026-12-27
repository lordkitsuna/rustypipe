//! Command line arguments

use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::str::FromStr;

use anyhow::Context;
use clap::{Args, Parser, Subcommand, ValueEnum};
use const_format::formatcp;
use rustypipe::client::ClientType;
use rustypipe::param::{search_filter, Country};

#[derive(Parser)]
#[clap(
    author,
    version = formatcp!("{}\nrustypipe {}", env!("CARGO_PKG_VERSION"), rustypipe::VERSION),
    about,
    long_about = None
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an independent command line switch"
)]
pub struct Cli {
    #[clap(subcommand)]
    pub command: Commands,
    /// Always generate a report (used for debugging)
    #[clap(long, global = true)]
    pub report: bool,
    /// YouTube visitor data ID
    #[clap(long, global = true)]
    pub vdata: Option<String>,
    /// YouTube content language
    #[clap(long, global = true)]
    pub lang: Option<String>,
    /// YouTube content country
    #[clap(long, global = true)]
    pub country: Option<String>,
    /// Use a specific timezone (e.g. Europe/Berlin, Australia/Sydney)
    #[cfg(feature = "timezone")]
    #[clap(long, global = true)]
    pub tz: Option<String>,
    /// Use local timezone
    #[clap(long, global = true)]
    pub tz_local: bool,
    /// Use authentication
    #[clap(long, global = true)]
    pub auth: bool,
    #[clap(long, global = true)]
    /// RustyPipe cache file
    pub cache_file: Option<PathBuf>,
    /// RustyPipe report folder
    #[clap(long, global = true)]
    pub report_dir: Option<PathBuf>,
    /// Path to rustypipe-botguard binary
    #[clap(long, global = true)]
    pub botguard_bin: Option<OsString>,
    /// Disable Botguard
    #[clap(long, global = true)]
    pub no_botguard: bool,
    /// Enable caching for session-bound PO tokens
    #[clap(long, global = true)]
    pub pot_cache: bool,
    /// Enable debug logging
    #[clap(short, long, global = true)]
    pub verbose: bool,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Download a video, playlist, album or the videos tab of a channel
    #[clap(alias = "dl")]
    Download(DownloadArgs),
    /// Extract video, playlist, album or channel data
    Get(GetArgs),
    /// Search YouTube
    Search(SearchArgs),
    /// Get your playback history
    History(HistoryArgs),
    /// Get the channels you subscribed to
    Subscriptions(SubscriptionsArgs),
    /// Get the playlists from your library
    Playlists {
        /// Output format
        #[clap(short, long, value_parser)]
        format: Option<Format>,
        /// Pretty-print output
        #[clap(long)]
        pretty: bool,
        /// Fetch pages until there are this many items. The last page is not cut
        #[clap(short, long, default_value_t = 20)]
        limit: usize,
        /// Use YouTube Music
        #[clap(short, long)]
        music: bool,
    },
    /// Get the albums from your library
    Albums {
        /// Output format
        #[clap(short, long, value_parser)]
        format: Option<Format>,
        /// Pretty-print output
        #[clap(long)]
        pretty: bool,
        /// Fetch pages until there are this many items. The last page is not cut
        #[clap(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Get the tracks from your library
    Tracks {
        /// Output format
        #[clap(short, long, value_parser)]
        format: Option<Format>,
        /// Pretty-print output
        #[clap(long)]
        pretty: bool,
        /// Fetch pages until there are this many items. The last page is not cut
        #[clap(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Get the latest music releases
    Releases {
        /// Get latest music videos
        #[clap(long)]
        videos: bool,
        /// Output format
        #[clap(short, long, value_parser)]
        format: Option<Format>,
        /// Pretty-print output
        #[clap(long)]
        pretty: bool,
    },
    /// Get YouTube Music charts
    Charts {
        /// Chart country
        country: Option<String>,
        /// Output format
        #[clap(short, long, value_parser)]
        format: Option<Format>,
        /// Pretty-print output
        #[clap(long)]
        pretty: bool,
    },
    /// Get a YouTube visitor data ID
    Vdata,
    /// Log in using your Google account
    Login {
        /// Log in using YouTube cookies (otherwise OAuth is used)
        #[clap(long)]
        cookie: bool,
        /// Path to cookie.txt
        #[clap(long)]
        cookies_txt: Option<PathBuf>,
    },
    /// Log out from your Google account
    Logout {
        /// Remove stored YouTube cookies (otherwise OAuth is used)
        #[clap(long)]
        cookie: bool,
    },
}

#[derive(Parser)]
#[group(multiple = false)]
pub struct DownloadTarget {
    /// Download to the given directory
    #[clap(short, long)]
    pub output: Option<PathBuf>,
    /// Download to the given file
    #[clap(long)]
    pub output_file: Option<PathBuf>,
    /// Download to a path determined by a template
    #[clap(long)]
    pub template: Option<String>,
}

#[derive(Args)]
pub struct DownloadArgs {
    /// ID or URL
    pub id: String,
    #[clap(flatten)]
    pub target: DownloadTarget,
    /// Video resolution (e.g. 720, 1080). Set to 0 for audio-only.
    #[clap(short, long)]
    pub resolution: Option<u32>,
    /// Download only the audio track and write track information
    #[clap(short, long)]
    pub audio: bool,
    /// Number of videos downloaded in parallel
    #[clap(short, long, default_value = "8")]
    pub parallel: NonZeroUsize,
    /// Use YouTube Music for downloading playlists
    #[clap(short, long)]
    pub music: bool,
    /// Limit the number of videos to download
    #[clap(short, long, default_value_t = 1000)]
    pub limit: usize,
    /// YT Client used to fetch player data
    #[clap(short, long)]
    pub client_type: Option<Vec<ClientTypeArg>>,
}

#[derive(Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an independent command line switch"
)]
pub struct GetArgs {
    /// ID or URL
    pub id: String,
    /// Output format
    #[clap(short, long, value_parser)]
    pub format: Option<Format>,
    /// Pretty-print output
    #[clap(long)]
    pub pretty: bool,
    /// Fetch pages until there are this many items. The last page is not cut
    #[clap(short, long, default_value_t = 20)]
    pub limit: usize,
    /// Channel tab
    #[clap(short, long, default_value = "videos")]
    pub tab: ChannelTab,
    /// Use YouTube Music
    #[clap(short, long)]
    pub music: bool,
    /// Fetch the RSS feed of a channel
    #[clap(long, conflicts_with = "music")]
    pub rss: bool,
    /// Get comments
    #[clap(long)]
    pub comments: Option<CommentsOrder>,
    /// Get lyrics for YTM tracks
    #[clap(long)]
    pub lyrics: bool,
    /// Get the player data instead of the video details
    #[clap(long, conflicts_with_all = ["music", "lyrics"])]
    pub player: bool,
    /// YT Client used to fetch player data
    #[clap(short, long)]
    pub client_type: Option<Vec<ClientTypeArg>>,
}

#[derive(Args)]
pub struct SearchArgs {
    /// Search query
    pub query: String,
    /// Output format
    #[clap(short, long, value_parser)]
    pub format: Option<Format>,
    /// Pretty-print output
    #[clap(long)]
    pub pretty: bool,
    /// Fetch pages until there are this many items. The last page is not cut
    #[clap(short, long, default_value_t = 20)]
    pub limit: usize,
    /// Filter results by item type
    #[clap(long)]
    pub item_type: Option<SearchItemType>,
    /// Filter results by video length
    #[clap(long)]
    pub length: Option<SearchLength>,
    /// Filter results by upload date
    #[clap(long)]
    pub date: Option<SearchUploadDate>,
    /// Sort search results
    #[clap(long)]
    pub order: Option<SearchOrder>,
    /// Channel ID for searching channel videos
    #[clap(long, conflicts_with = "music")]
    pub channel: Option<String>,
    /// Search YouTube Music in the given category
    #[clap(short, long)]
    pub music: Option<MusicSearchCategory>,
}

#[derive(Args)]
pub struct HistoryArgs {
    /// Output format
    #[clap(short, long, value_parser)]
    pub format: Option<Format>,
    /// Pretty-print output
    #[clap(long)]
    pub pretty: bool,
    /// Fetch pages until there are this many items. The last page is not cut
    #[clap(short, long, default_value_t = 20)]
    pub limit: usize,
    /// Use YouTube Music
    #[clap(short, long)]
    pub music: bool,
    /// Search YouTube playback history
    #[clap(long, conflicts_with = "music")]
    pub search: Option<String>,
}

#[derive(Args)]
pub struct SubscriptionsArgs {
    /// Output format
    #[clap(short, long, value_parser)]
    pub format: Option<SubscriptionFormat>,
    /// Pretty-print output
    #[clap(long)]
    pub pretty: bool,
    /// Fetch pages until there are this many items. The last page is not cut
    #[clap(short, long, default_value_t = 20)]
    pub limit: usize,
    /// Use YouTube Music
    #[clap(short, long)]
    pub music: bool,
    /// Output YouTube subscription feed
    #[clap(long, conflicts_with = "music")]
    pub feed: bool,
}

#[derive(Default, Copy, Clone, ValueEnum)]
pub enum Format {
    #[default]
    Json,
    Yaml,
}

#[derive(Debug, Default, Copy, Clone, ValueEnum)]
pub enum SubscriptionFormat {
    #[default]
    Json,
    Yaml,
    Newpipe,
    Opml,
}

#[derive(Debug, Copy, Clone, ValueEnum)]
pub enum ChannelTab {
    Videos,
    Shorts,
    Live,
    Playlists,
    Info,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum CommentsOrder {
    Top,
    Latest,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum SearchItemType {
    Video,
    Channel,
    Playlist,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum SearchLength {
    /// < 4min
    Short,
    /// 4-20min
    Medium,
    /// > 20min
    Long,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum SearchUploadDate {
    /// 1 hour old or newer
    Hour,
    /// 1 day old or newer
    Day,
    /// 1 week old or newer
    Week,
    /// 1 month old or newer
    Month,
    /// 1 year old or newer
    Year,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum SearchOrder {
    /// Sort by Like/Dislike ratio
    Rating,
    /// Sort by upload date
    Date,
    /// Sort by view count
    Views,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
pub enum MusicSearchCategory {
    All,
    Tracks,
    Videos,
    Artists,
    Albums,
    PlaylistsYtm,
    PlaylistsCommunity,
    Users,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
pub enum ClientTypeArg {
    Desktop,
    Mobile,
    Tv,
    Android,
    Ios,
}

impl From<SearchItemType> for search_filter::ItemType {
    fn from(value: SearchItemType) -> Self {
        match value {
            SearchItemType::Video => search_filter::ItemType::Video,
            SearchItemType::Channel => search_filter::ItemType::Channel,
            SearchItemType::Playlist => search_filter::ItemType::Playlist,
        }
    }
}

impl From<SearchLength> for search_filter::Length {
    fn from(value: SearchLength) -> Self {
        match value {
            SearchLength::Short => search_filter::Length::Short,
            SearchLength::Medium => search_filter::Length::Medium,
            SearchLength::Long => search_filter::Length::Long,
        }
    }
}

impl From<SearchUploadDate> for search_filter::UploadDate {
    fn from(value: SearchUploadDate) -> Self {
        match value {
            SearchUploadDate::Hour => search_filter::UploadDate::Hour,
            SearchUploadDate::Day => search_filter::UploadDate::Day,
            SearchUploadDate::Week => search_filter::UploadDate::Week,
            SearchUploadDate::Month => search_filter::UploadDate::Month,
            SearchUploadDate::Year => search_filter::UploadDate::Year,
        }
    }
}

impl From<SearchOrder> for search_filter::Order {
    fn from(value: SearchOrder) -> Self {
        match value {
            SearchOrder::Rating => search_filter::Order::Rating,
            SearchOrder::Date => search_filter::Order::Date,
            SearchOrder::Views => search_filter::Order::Views,
        }
    }
}

impl From<ClientTypeArg> for ClientType {
    fn from(value: ClientTypeArg) -> Self {
        match value {
            ClientTypeArg::Desktop => Self::Desktop,
            ClientTypeArg::Mobile => Self::Mobile,
            ClientTypeArg::Tv => Self::Tv,
            ClientTypeArg::Android => Self::Android,
            ClientTypeArg::Ios => Self::Ios,
        }
    }
}

impl From<SubscriptionFormat> for Format {
    fn from(value: SubscriptionFormat) -> Self {
        match value {
            SubscriptionFormat::Json => Self::Json,
            SubscriptionFormat::Yaml => Self::Yaml,
            _ => Self::default(),
        }
    }
}

/// Parse a country code in upper or lower case
pub fn parse_country(country: &str) -> anyhow::Result<Country> {
    Country::from_str(&country.to_ascii_uppercase()).context("invalid country")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use clap::CommandFactory;

    use super::*;

    #[test]
    fn arguments_are_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn options_without_effect_are_rejected() {
        for arguments in [
            "history --music --search a",
            "search a --music tracks --channel UC2DjFE7Xf11URZqWBigcVOQ",
            "subscriptions --music --feed",
            "get a --music --rss",
            "get a --music --player",
            "get a --lyrics --player",
        ] {
            let arguments = ["rustypipe"].into_iter().chain(arguments.split(' '));
            let error = Cli::try_parse_from(arguments).map(|_| ()).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
        for arguments in ["history --search a", "get a --music --lyrics"] {
            let arguments = ["rustypipe"].into_iter().chain(arguments.split(' '));
            Cli::try_parse_from(arguments).map(|_| ()).unwrap();
        }
    }

    fn long_options(command: &clap::Command, options: &mut BTreeSet<String>) {
        options.extend(
            command
                .get_arguments()
                .filter_map(|argument| argument.get_long())
                .map(str::to_owned),
        );
        for subcommand in command.get_subcommands() {
            long_options(subcommand, options);
        }
    }

    fn values<T: ValueEnum>() -> String {
        let names = T::value_variants()
            .iter()
            .filter_map(ValueEnum::to_possible_value)
            .map(|value| value.get_name().to_owned())
            .collect::<Vec<_>>();
        names.join(", ")
    }

    #[test]
    fn readme_names_existing_options() {
        let readme = include_str!("../README.md");

        let mut options = BTreeSet::new();
        long_options(&Cli::command(), &mut options);
        // Needs the `timezone` feature
        options.insert("tz".to_owned());
        for part in readme.split("--").skip(1) {
            let option = part
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                .collect::<String>();
            assert!(
                option.is_empty() || options.contains(&option),
                "--{option} does not exist"
            );
        }

        let text = readme.split_whitespace().collect::<Vec<_>>().join(" ");
        for names in [values::<ClientTypeArg>(), values::<MusicSearchCategory>()] {
            assert!(
                text.contains(&format!("(options: {names}")),
                "{names} is missing"
            );
        }
    }

    #[test]
    fn country_in_any_case() {
        assert_eq!(parse_country("de").unwrap(), Country::De);
        assert_eq!(parse_country("DE").unwrap(), Country::De);
        parse_country("1").unwrap_err();
    }

    #[test]
    fn parallel_has_a_limit() {
        // The stream combinator takes 0 as "no limit"
        assert!(
            Cli::try_parse_from(["rustypipe", "download", "id", "--parallel", "0"]).is_err(),
            "0 is rejected"
        );
        Cli::try_parse_from(["rustypipe", "download", "id"])
            .map(|_| ())
            .unwrap();
    }
}
