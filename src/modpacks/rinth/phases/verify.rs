//! Checks every filtered pack file landed in the instance.

use super::super::installer::{RinthInstallState, file_to_object};
use crate::engine::FileDownloader;
use crate::error::{Result, UraniumError};
use crate::modpacks::rinth::steps::{RinthCtx, RinthStep};

/// Verifies installed files exist; hash checks already ran during download.
///
/// Files skipped at queue time (no download URL or unsafe path) are skipped
/// here too, mirroring [`file_to_object`].
pub(crate) struct VerifyStep;

impl RinthStep for VerifyStep {
    async fn run<T: FileDownloader>(
        &mut self,
        ctx: &mut RinthCtx<'_, T>,
    ) -> Result<RinthInstallState> {
        // -- Check presence of each expected file
        for file in ctx.files {
            let Some(obj) = file_to_object(file, ctx.instance_dir) else {
                continue;
            };
            if !obj.path.exists() {
                return Err(UraniumError::FileNotFound(obj.path.display().to_string()));
            }
        }
        Ok(RinthInstallState::Completed)
    }
}

#[cfg(test)]
mod tests {
    use mine_data_structs::rinth::{Env, Hashes, PackMeta, RinthMdFiles, Side};

    use super::*;
    use crate::test_support::{FakeDownloader, TestResult};

    fn rinth_file(path: &str, downloads: Vec<String>) -> RinthMdFiles {
        RinthMdFiles {
            path: path.into(),
            hashes: Hashes {
                sha1: "aaa".into(),
                sha512: "aaa512".into(),
            },
            downloads,
            file_size: 10,
            env: Env::default(),
        }
    }

    #[tokio::test]
    async fn succeeds_when_all_expected_files_exist() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let mod_path = dir.path().join("mods/a.jar");
        std::fs::create_dir_all(mod_path.parent().unwrap())?;
        std::fs::write(&mod_path, b"jar")?;

        let files = [rinth_file(
            "mods/a.jar",
            vec!["https://example.com/a.jar".into()],
        )];
        let requester = reqwest::Client::new();
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut dl = FakeDownloader::new();
        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &files,
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };

        assert_eq!(
            VerifyStep
                .run(&mut ctx)
                .await?,
            RinthInstallState::Completed
        );
        Ok(())
    }

    #[tokio::test]
    async fn errors_when_expected_file_is_missing() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let files = [rinth_file(
            "mods/missing.jar",
            vec!["https://example.com/missing.jar".into()],
        )];
        let requester = reqwest::Client::new();
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut dl = FakeDownloader::new();
        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &files,
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };

        let err = VerifyStep
            .run(&mut ctx)
            .await
            .expect_err("missing file should fail verify");
        assert!(matches!(err, UraniumError::FileNotFound(_)));
        Ok(())
    }

    #[tokio::test]
    async fn skips_url_less_and_escaping_files() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let files = [
            rinth_file("mods/no_url.jar", vec![]),
            rinth_file("../escape.jar", vec!["https://example.com/e.jar".into()]),
        ];
        let requester = reqwest::Client::new();
        let meta = PackMeta {
            minecraft_version: None,
            loader: None,
        };
        let mut dl = FakeDownloader::new();
        let mut ctx = RinthCtx {
            instance_dir: dir.path(),
            tmp: None,
            meta: &meta,
            files: &files,
            side: Side::Client,
            downloader: &mut dl,
            requester: &requester,
        };

        assert_eq!(
            VerifyStep
                .run(&mut ctx)
                .await?,
            RinthInstallState::Completed
        );
        Ok(())
    }
}
