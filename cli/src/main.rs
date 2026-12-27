#![doc = include_str!("../README.md")]
#![warn(clippy::todo, clippy::dbg_macro)]

mod args;
mod auth;
mod download;
mod get;
mod library;
mod music;
mod output;
mod search;

use std::fs;
use std::io::{self, Write};
use std::process;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use indicatif::MultiProgress;
use owo_colors::OwoColorize;
use rustypipe::cache::FileStorage;
use rustypipe::client::RustyPipe;
use rustypipe::param::Language;
use rustypipe::report::FileReporter;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

use crate::args::{Cli, Commands};
use crate::output::terminal;

/// Stderr writer that suspends the progress bars before printing logs
#[derive(Clone)]
struct ProgWriter(MultiProgress);

impl<'a> MakeWriter<'a> for ProgWriter {
    type Writer = ProgWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl Write for ProgWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.suspend(|| io::stderr().write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().flush()
    }
}

#[tokio::main]
async fn main() {
    if let Err(e) = Box::pin(run()).await {
        let message = format!("{} {e:#}", "Error:".red().bold());
        anstream::eprintln!("{}", terminal::clean(&message));
        process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let multi = MultiProgress::new();

    let mut env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    if cli.verbose {
        env_filter = env_filter.add_directive(
            "rustypipe=debug"
                .parse()
                .expect("the directive is a valid constant"),
        );
    }

    tracing_subscriber::fmt::SubscriberBuilder::default()
        .with_env_filter(env_filter)
        .with_writer(ProgWriter(multi.clone()))
        .init();

    let mut storage_dir = dirs::data_dir().context("no data directory found")?;
    storage_dir.push("rustypipe");

    if cli.cache_file.is_none() || cli.report_dir.is_none() {
        fs::create_dir_all(&storage_dir).context("could not create the data directory")?;
    }

    let mut rp = RustyPipe::builder()
        .storage_dir(storage_dir)
        .visitor_data_opt(cli.vdata)
        .timeout(Duration::from_secs(15));

    if let Some(cache_file) = cli.cache_file {
        rp = rp.storage(Box::new(FileStorage::new(cache_file)));
    }
    if cli.report {
        rp = rp
            .report()
            .reporter(Box::new(FileReporter::new("rustypipe_reports")));
    }
    if let Some(report_dir) = cli.report_dir {
        rp = rp.reporter(Box::new(FileReporter::new(report_dir)));
    }
    if let Some(lang) = cli.lang {
        rp = rp.lang(Language::from_str(&lang).context("invalid language")?);
    }
    if let Some(country) = cli.country {
        rp = rp.country(args::parse_country(&country)?);
    }
    if let Some(botguard_bin) = cli.botguard_bin {
        rp = rp.botguard_bin(botguard_bin);
    }
    if cli.tz_local {
        rp = rp.timezone_local();
    }

    #[cfg(feature = "timezone")]
    if let Some(timezone) = cli.tz {
        use time::OffsetDateTime;
        use time_tz::{Offset, TimeZone};

        let tz = time_tz::timezones::get_by_name(&timezone).context("invalid timezone")?;
        let offset = tz
            .get_offset_utc(&OffsetDateTime::now_utc())
            .to_utc()
            .whole_minutes();
        rp = rp.timezone(tz.name(), offset);
    }

    if cli.no_botguard {
        rp = rp.no_botguard();
    }
    if cli.pot_cache {
        rp = rp.po_token_cache();
    }
    if cli.auth {
        rp = rp.authenticated();
    }
    let rp = rp.build()?;

    // Boxed, since the future of each command is large
    match cli.command {
        Commands::Download(args) => Box::pin(download::run(&rp, args, multi)).await,
        Commands::Get(args) => Box::pin(get::run(&rp, &args)).await,
        Commands::Search(args) => Box::pin(search::run(&rp, args)).await,
        Commands::History(args) => library::history(&rp, args).await,
        Commands::Subscriptions(args) => library::subscriptions(&rp, args).await,
        Commands::Playlists {
            format,
            pretty,
            limit,
            music,
        } => library::playlists(&rp, format, pretty, limit, music).await,
        Commands::Albums {
            format,
            pretty,
            limit,
        } => library::albums(&rp, format, pretty, limit).await,
        Commands::Tracks {
            format,
            pretty,
            limit,
        } => library::tracks(&rp, format, pretty, limit).await,
        Commands::Releases {
            videos,
            format,
            pretty,
        } => music::releases(&rp, videos, format, pretty).await,
        Commands::Charts {
            country,
            format,
            pretty,
        } => music::charts(&rp, country, format, pretty).await,
        Commands::Vdata => {
            let vd = rp.query().get_visitor_data(true).await?;
            terminal::paintln!("{vd}");
            Ok(())
        }
        Commands::Login {
            cookie,
            cookies_txt,
        } => auth::login(&rp, cookie, cookies_txt).await,
        Commands::Logout { cookie } => auth::logout(&rp, cookie).await,
    }
}
