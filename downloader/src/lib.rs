#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs, clippy::todo, clippy::dbg_macro)]

mod convert;
mod dest;
mod downloader;
mod error;
mod query;
mod reservation;
#[cfg(feature = "audiotag")]
mod tag;
mod transfer;
mod util;
mod video;

pub use downloader::{Downloader, DownloaderBuilder};
pub use error::DownloadError;
pub use query::{DownloadQuery, DownloadResult};
pub use video::{DownloadVideo, DownloadVideoFormat};
