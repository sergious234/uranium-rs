use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use log::info;

use crate::common::constants::EXECUTABLE_MODE;
use crate::engine::{DownloadableObject, FileDownloader, HashType};
use crate::error::{Result, UraniumError};
use crate::minecraft::steps::InstallCtx;

pub(crate) async fn install_client<T: FileDownloader + Send + Sync>(
    ctx: &mut InstallCtx<'_, T>,
) -> Result<()> {
    let instance_folder = ctx
        .dot_minecraft_path
        .join("versions")
        .join(&ctx.instance.id);

    if !instance_folder.exists() {
        std::fs::create_dir_all(&instance_folder).map_err(|e| {
            UraniumError::other(format!(
                "Couldn't create instance folder {instance_folder:?}: {e}",
            ))
        })?;
    }

    check_client(ctx, &instance_folder).await?;
    check_instance(ctx, &instance_folder)?;
    Ok(())
}

async fn check_client<T: FileDownloader + Send + Sync>(
    ctx: &mut InstallCtx<'_, T>,
    instance_folder: &Path,
) -> Result<()> {
    let client_path = instance_folder.join(ctx.instance.id.clone() + ".jar");
    download_client(ctx, client_path.clone()).await?;
    Ok(())
}

async fn download_client<T: FileDownloader + Send + Sync>(
    ctx: &mut InstallCtx<'_, T>,
    client_path: PathBuf,
) -> Result<()> {
    info!("Downloading client!");
    const CLIENT: &str = "client";
    let (url, hash) = ctx
        .instance
        .downloads
        .get(CLIENT)
        .map(|i| (&i.url, i.sha1.to_string()))
        .ok_or(UraniumError::Other(
            "Client .jar not found in the minecraft instance".to_owned(),
        ))?;
    let obj = DownloadableObject::new(url, &client_path, Some(HashType::Sha1(hash)));
    ctx.downloader.add_object(obj);
    // Queue only: the DownloadingAssets phase drains per batch.
    // Pre-create the jar so the exec bit survives the later
    // truncate-in-place write (empty files never hash-match, so the
    // entry stays queued).

    tokio::fs::File::create(&client_path)
        .await
        .map_err(|e| {
            UraniumError::Other(format!(
                "Couldn't create the client file {client_path:?}: {e}"
            ))
        })?;

    #[cfg(target_os = "linux")]
    {
        std::fs::set_permissions(
            &client_path,
            std::fs::Permissions::from_mode(EXECUTABLE_MODE),
        )?
    }

    Ok(())
}

fn check_instance<T: FileDownloader>(
    ctx: &InstallCtx<'_, T>,
    instance_folder: &Path,
) -> Result<()> {
    let instance_path = instance_folder.join(ctx.instance.id.clone() + ".json");
    if !instance_path.exists() {
        info!("Writing client json!");
        let mut instance_file = std::fs::File::create(instance_path)?;
        let content =
            serde_json::to_string(ctx.instance).map_err(|e| UraniumError::Other(e.to_string()))?;
        instance_file.write_all(content.as_bytes())?;
    }
    Ok(())
}

pub(crate) fn get_index_path(installation_path: &Path, index_name: &Path) -> PathBuf {
    installation_path
        .join("assets")
        .join("indexes")
        .join(index_name)
}

pub(crate) fn get_lib_path(installation_path: &Path, lib_path: &Path) -> PathBuf {
    installation_path
        .join("libraries")
        .join(lib_path)
}

#[cfg(test)]
mod tests {
    use mine_data_structs::minecraft::{AssetIndex, DownloadData};

    use super::*;
    use crate::test_support::{FakeDownloader, TestResult, dummy_root};

    fn sample_asset_index() -> AssetIndex {
        AssetIndex {
            id: "17".into(),
            sha1: "000".into(),
            size: 0,
            total_size: 0,
            url: "https://example.com/17.json".into(),
        }
    }

    #[tokio::test]
    async fn install_client_queues_jar_writes_version_json_and_sets_exec_bit() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let root = dummy_root(
            "1.21.4",
            Some(DownloadData {
                sha1: "abc123".into(),
                size: 42,
                url: "https://example.com/client.jar".into(),
            }),
            Box::new([]),
            sample_asset_index(),
        );
        let requester = reqwest::Client::new();
        let mut dl = FakeDownloader::new();
        let mut ctx = InstallCtx {
            dot_minecraft_path: dir.path(),
            instance: &root,
            requester: &requester,
            downloader: &mut dl,
        };

        install_client(&mut ctx).await?;

        let version_dir = dir
            .path()
            .join("versions/1.21.4");
        let jar_path = version_dir.join("1.21.4.jar");
        let json_path = version_dir.join("1.21.4.json");

        assert_eq!(dl.objects.len(), 1);
        assert_eq!(dl.objects[0].url, "https://example.com/client.jar");
        assert_eq!(dl.objects[0].path, jar_path);
        assert!(matches!(dl.objects[0].hash, Some(HashType::Sha1(ref h)) if h == "abc123"));
        assert!(jar_path.exists());
        assert!(json_path.exists());

        #[cfg(target_os = "linux")]
        {
            let mode = std::fs::metadata(&jar_path)?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, EXECUTABLE_MODE);
        }

        Ok(())
    }

    #[tokio::test]
    async fn install_client_errors_when_client_download_missing() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let root = dummy_root("1.21.4", None, Box::new([]), sample_asset_index());
        let requester = reqwest::Client::new();
        let mut dl = FakeDownloader::new();
        let mut ctx = InstallCtx {
            dot_minecraft_path: dir.path(),
            instance: &root,
            requester: &requester,
            downloader: &mut dl,
        };

        let err = install_client(&mut ctx)
            .await
            .expect_err("missing client entry should fail");
        assert!(matches!(err, UraniumError::Other(_)));
        assert!(dl.objects.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn install_client_preserves_existing_version_json() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let version_dir = dir
            .path()
            .join("versions/1.21.4");
        std::fs::create_dir_all(&version_dir)?;
        let json_path = version_dir.join("1.21.4.json");
        std::fs::write(&json_path, r#"{"custom":"keep-me"}"#)?;

        let root = dummy_root(
            "1.21.4",
            Some(DownloadData {
                sha1: "abc123".into(),
                size: 42,
                url: "https://example.com/client.jar".into(),
            }),
            Box::new([]),
            sample_asset_index(),
        );
        let requester = reqwest::Client::new();
        let mut dl = FakeDownloader::new();
        let mut ctx = InstallCtx {
            dot_minecraft_path: dir.path(),
            instance: &root,
            requester: &requester,
            downloader: &mut dl,
        };

        install_client(&mut ctx).await?;

        assert_eq!(
            std::fs::read_to_string(&json_path)?,
            r#"{"custom":"keep-me"}"#
        );
        Ok(())
    }

    #[test]
    fn path_helpers_join_expected_subdirectories() {
        assert_eq!(
            get_index_path(Path::new("/mc"), Path::new("17.json")),
            PathBuf::from("/mc/assets/indexes/17.json")
        );
        assert_eq!(
            get_lib_path(Path::new("/mc"), Path::new("org/example/a.jar")),
            PathBuf::from("/mc/libraries/org/example/a.jar")
        );
    }
}
