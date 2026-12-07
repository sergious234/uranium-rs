//! Drives the mod-file download queue to completion.

use super::super::installer::RinthInstallState;
use crate::engine::{FileDownloader, ProgressStatus};
use crate::error::Result;
use crate::modpacks::rinth::steps::{RinthCtx, RinthStep};

/// Polls the file downloader; reports `Verifying` once the queue drains.
pub(crate) struct FilesStep;

impl RinthStep for FilesStep {
    async fn run<T: FileDownloader>(
        &mut self,
        ctx: &mut RinthCtx<'_, T>,
    ) -> Result<RinthInstallState> {
        match ctx
            .downloader
            .progress()
            .await?
        {
            ProgressStatus::Finished { .. } => Ok(RinthInstallState::Verifying),
            _ => Ok(RinthInstallState::DownloadingFiles),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mine_data_structs::rinth::{PackMeta, Side};

    use super::*;
    use crate::engine::DownloadableObject;
    use crate::test_support::{FakeDownloader, TestResult};

    #[tokio::test]
    async fn stays_in_downloading_until_queue_finishes() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let requester = reqwest::Client::new();
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut dl = FakeDownloader::new();
        dl.add_objects([
            DownloadableObject::new("https://example.com/a.jar", Path::new("/tmp/a.jar"), None),
            DownloadableObject::new("https://example.com/b.jar", Path::new("/tmp/b.jar"), None),
        ]);

        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &[],
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };

        let mut step = FilesStep;
        assert_eq!(
            step.run(&mut ctx).await?,
            RinthInstallState::DownloadingFiles
        );
        assert_eq!(step.run(&mut ctx).await?, RinthInstallState::Verifying);
        Ok(())
    }

    #[tokio::test]
    async fn propagates_downloader_error() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let requester = reqwest::Client::new();
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut dl = FakeDownloader::new().failing_with("network down");
        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &[],
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };

        let err = FilesStep
            .run(&mut ctx)
            .await
            .expect_err("error should propagate");
        assert!(
            err.to_string()
                .contains("network down")
        );
        Ok(())
    }
}
