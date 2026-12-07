//! NeoForge loader install (not supported yet).
//!
//! Same long pole as Forge: Maven resolution plus installer processors that
//! execute under a JVM at install time. Stub keeps dispatch total until then.

use mine_data_structs::rinth::LoaderKind;

use super::{LoaderCtx, LoaderInstallStep};
use crate::engine::FileDownloader;
use crate::error::{Result, UraniumError};

/// Placeholder for a future NeoForge installer.
pub struct NeoForgeStep;

impl LoaderInstallStep for NeoForgeStep {
    fn loader(&self) -> LoaderKind {
        LoaderKind::NeoForge
    }

    async fn install<T: FileDownloader>(&mut self, _ctx: &mut LoaderCtx<'_, T>) -> Result<String> {
        Err(UraniumError::other(
            "neoforge loader installation is not supported yet",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeDownloader, TestResult};

    #[tokio::test]
    async fn neoforge_is_unsupported() -> TestResult<()> {
        let tmp = tempfile::tempdir()?;
        let requester = reqwest::Client::new();
        let mut dl = FakeDownloader::new();
        let mut ctx = LoaderCtx {
            instance_dir: tmp.path(),
            mc_version: "1.21",
            loader_version: "21.0.1",
            downloader: &mut dl,
            requester: &requester,
        };
        let err = NeoForgeStep
            .install(&mut ctx)
            .await
            .expect_err("neoforge stub should return unsupported error");
        assert!(
            err.to_string()
                .contains("not supported yet")
        );
        assert_eq!(NeoForgeStep.loader(), LoaderKind::NeoForge);
        Ok(())
    }
}
