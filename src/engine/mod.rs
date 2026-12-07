//! Core generic downloader.
//! Provides `FileDownloader` trait and concrete generic `Downloader`.

mod downloader;
mod legacy;
mod types;

pub use downloader::Downloader;
#[allow(deprecated)]
pub use legacy::LegacyDownloader;
pub use types::{DownloadState, DownloadableObject, FileDownloader, HashType, ProgressStatus};
