//! Developer tool: downloads test files, collects text samples in every language and
//! generates the dictionary and the list of locales

mod abtest;
mod collect_album_types;
mod collect_album_versions_titles;
mod collect_chan_prefixes;
mod collect_history_dates;
mod collect_large_numbers;
mod collect_playlist_dates;
mod collect_video_dates;
mod collect_video_durations;
mod download_testfiles;
mod gen_dictionary;
mod gen_locales;
mod model;
mod util;

use std::num::NonZeroUsize;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
struct Cli {
    #[clap(subcommand)]
    command: Commands,
    /// Number of simultaneous requests
    #[clap(short, default_value = "8")]
    concurrency: NonZeroUsize,
}

#[derive(Subcommand)]
enum Commands {
    CollectPlaylistDates,
    CollectLargeNumbers,
    CollectAlbumTypes,
    CollectVideoDurations,
    CollectVideoDates,
    CollectHistoryDates,
    CollectMusicHistoryDates,
    CollectChanPrefixes,
    CollectAlbumVersionsTitles,
    ParsePlaylistDates,
    ParseHistoryDates,
    ParseLargeNumbers,
    ParseAlbumTypes,
    ParseVideoDurations,
    ParseChanPrefixes,
    ParseAlbumVersionsTitles,
    GenLocales,
    GenDict,
    DownloadTestfiles {
        /// Also download the history, subscriptions and library of the logged-in account.
        /// Remove all personal data from these files before committing them.
        #[clap(long)]
        user_data: bool,
    },
    AbTest {
        #[clap(value_parser)]
        id: Option<u16>,
        #[clap(short, default_value = "100")]
        n: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    let concurrency = cli.concurrency.get();

    match cli.command {
        Commands::CollectPlaylistDates => collect_playlist_dates::collect_dates(concurrency).await,
        Commands::CollectLargeNumbers => {
            collect_large_numbers::collect_large_numbers(concurrency).await
        }
        Commands::CollectAlbumTypes => collect_album_types::collect_album_types(concurrency).await,
        Commands::CollectVideoDurations => {
            collect_video_durations::collect_video_durations(concurrency).await
        }
        Commands::CollectVideoDates => collect_video_dates::collect_video_dates(concurrency).await,
        Commands::CollectHistoryDates => collect_history_dates::collect_dates().await,
        Commands::CollectMusicHistoryDates => collect_history_dates::collect_dates_music().await,
        Commands::CollectChanPrefixes => collect_chan_prefixes::collect_chan_prefixes().await,
        Commands::CollectAlbumVersionsTitles => {
            collect_album_versions_titles::collect_album_versions_titles().await
        }
        Commands::ParsePlaylistDates => collect_playlist_dates::write_samples_to_dict(),
        Commands::ParseHistoryDates => collect_history_dates::write_samples_to_dict(),
        Commands::ParseLargeNumbers => collect_large_numbers::write_samples_to_dict(),
        Commands::ParseAlbumTypes => collect_album_types::write_samples_to_dict(),
        Commands::ParseVideoDurations => collect_video_durations::parse_video_durations(),
        Commands::ParseChanPrefixes => collect_chan_prefixes::write_samples_to_dict(),
        Commands::ParseAlbumVersionsTitles => {
            collect_album_versions_titles::write_samples_to_dict()
        }
        Commands::GenLocales => gen_locales::generate_locales().await,
        Commands::GenDict => gen_dictionary::generate_dictionary(),
        Commands::DownloadTestfiles { user_data } => {
            download_testfiles::download_testfiles(user_data).await
        }
        Commands::AbTest { id: Some(id), n } => {
            let ab = abtest::ABTest::try_from(id)
                .ok()
                .with_context(|| format!("there is no A/B test #{id}"))?;
            let res = abtest::run_test(ab, n, concurrency).await?;
            eprintln!(
                "{}/{} occurrences ({:.1}%)",
                res.occurrences,
                n,
                res.occurrences as f32 / n as f32 * 100.0
            );
            eprintln!(
                "visitor_data (present): {}",
                res.vd_present.as_deref().unwrap_or("n/a")
            );
            eprintln!(
                "visitor_data (absent):  {}",
                res.vd_absent.as_deref().unwrap_or("n/a")
            );
            Ok(())
        }
        Commands::AbTest { id: None, n } => {
            let res = abtest::run_all_tests(n, concurrency).await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_must_not_be_zero() {
        let parse = |n: &str| Cli::try_parse_from(["codegen", "-c", n, "gen-dict"]);

        assert_eq!(parse("2").ok().map(|cli| cli.concurrency.get()), Some(2));
        assert!(parse("0").is_err(), "no request would ever start");
    }

    #[test]
    fn account_data_only_on_request() {
        let user_data = |args: &[&str]| match Cli::try_parse_from(args).ok()?.command {
            Commands::DownloadTestfiles { user_data } => Some(user_data),
            _ => None,
        };

        assert_eq!(user_data(&["codegen", "download-testfiles"]), Some(false));
        assert_eq!(
            user_data(&["codegen", "download-testfiles", "--user-data"]),
            Some(true)
        );
    }
}
