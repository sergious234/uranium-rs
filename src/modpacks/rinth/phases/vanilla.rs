//! Installs the vanilla Minecraft version the pack depends on.
//!
//! Polls one vanilla batch per call so the installer re-emits
//! `InstallingMinecraft` until vanilla completes. Uses the engine-default
//! downloader; the installer's custom `T` governs mod-file downloads only.

use super::super::installer::RinthInstallState;
use crate::engine::FileDownloader;
use crate::error::Result;
use crate::minecraft::installer::{InstallState, Installer};
use crate::modpacks::rinth::steps::{RinthCtx, RinthStep};

/// Polls the pack's `dependencies.minecraft` install, one batch per call.
pub(crate) struct VanillaStep {
    vanilla: Option<Installer>,
}

impl VanillaStep {
    pub(crate) fn new() -> Self {
        Self { vanilla: None }
    }

    /// Batches still pending in the vanilla queue (0 before init or done).
    pub(crate) fn requests_left(&self) -> usize {
        self.vanilla
            .as_ref()
            .map_or(0, |i| {
                if i.progress() == InstallState::Completed {
                    0
                } else {
                    1
                }
            })
    }
}

impl RinthStep for VanillaStep {
    async fn run<T: FileDownloader>(
        &mut self,
        ctx: &mut RinthCtx<'_, T>,
    ) -> Result<RinthInstallState> {
        // -- Skip packs with no MC version
        let Some(version) = ctx
            .meta
            .minecraft_version
            .clone()
        else {
            return Ok(RinthInstallState::CopyingOverrides);
        };

        // -- Init on first poll, then one vanilla batch per call
        let dl = match self.vanilla.as_mut() {
            Some(dl) => dl,
            None => {
                let dl = Installer::new(ctx.instance_dir.to_owned(), &version).await?;
                self.vanilla.insert(dl)
            }
        };
        match dl.next_state().await {
            Some(InstallState::Completed) => Ok(RinthInstallState::CopyingOverrides),
            _ => Ok(RinthInstallState::InstallingMinecraft),
        }
    }
}

#[cfg(test)]
mod tests {
    use mine_data_structs::rinth::{PackMeta, Side};

    use super::*;
    use crate::{config::DownloaderConfig, engine::Downloader};

    type TestResult<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn skips_pack_without_minecraft_version() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let requester = reqwest::Client::new();
        let mut dl = Downloader::from_config(DownloaderConfig::default());
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &[],
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };
        let mut step = VanillaStep::new();
        assert!(matches!(
            step.run(&mut ctx).await?,
            RinthInstallState::CopyingOverrides
        ));
        assert_eq!(step.requests_left(), 0);
        Ok(())
    }
}
