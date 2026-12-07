use std::path::{Path, PathBuf};

use log::error;
use mine_data_structs::minecraft::{ObjectData, Resources};
use tokio::io::AsyncWriteExt;

use crate::engine::{DownloadableObject, HashType};
use crate::error::{IoContext, Result, UraniumError};

pub const ASSETS_PATH: &str = "assets/";
pub const OBJECTS_PATH: &str = "objects";

pub(crate) async fn get_resources(
    requester: &reqwest::Client,
    instance: &mine_data_structs::minecraft::Root,
) -> Result<Resources> {
    let resources: Resources = requester
        .get(&instance.asset_index.url)
        .send()
        .await?
        .json::<Resources>()
        .await?;
    Ok(resources)
}

pub(crate) fn get_assets_objects(
    minecraft_path: &Path,
    resources: Resources,
) -> impl Iterator<Item = DownloadableObject> {
    let base = PathBuf::from(ASSETS_PATH).join(OBJECTS_PATH);
    resources
        .objects
        .into_values()
        .map(move |obj| {
            let url = obj.get_link();
            let path = base
                .join(&obj.hash[..2])
                .join(&obj.hash);
            DownloadableObject::new(
                &url,
                &minecraft_path.join(path),
                Some(HashType::Sha1(obj.hash.to_owned())),
            )
        })
}

pub(crate) async fn create_indexes(
    minecraft_path: &Path,
    index_name: &str,
    resources: &Resources,
) -> Result<()> {
    let indexes_path = minecraft_path
        .join(ASSETS_PATH)
        .join("indexes")
        .join(index_name);
    if let Some(parent) = indexes_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| {
                UraniumError::Other(format!(
                    "Couldn't create dir {indexes_path:?} for assets with error: {e:?}"
                ))
            })?;
    }

    let mut indexes = tokio::fs::File::create(&indexes_path).await?;
    indexes
        .write_all(
            serde_json::to_string(resources)
                .map_err(|err| UraniumError::Other(err.to_string()))?
                .as_bytes(),
        )
        .await
        .map(|e| {
            UraniumError::Other(format!(
                "Couldn't write the index file {indexes_path:?} with err: {e:?}"
            ))
        })?;

    indexes.flush().await?;
    indexes.sync_all().await?;
    Ok(())
}

pub(crate) fn create_assets_folders<'a>(
    minecraft_path: &Path,
    objects: impl Iterator<Item = &'a ObjectData>,
) -> Result<()> {
    const INDEXES_PATH: &str = "assets/indexes";
    std::fs::create_dir_all(minecraft_path.join(INDEXES_PATH))
        .io_context(|| format!("Couldn't create {INDEXES_PATH}"))
        .inspect_err(|e| error!("{e}"))?;

    const ASSETS_PATH: &str = "assets/";
    std::fs::create_dir_all(minecraft_path.join(ASSETS_PATH))
        .io_context(|| format!("Couldn't create {ASSETS_PATH} dir"))
        .inspect_err(|e| error!("{}", e))?;

    let objs_dir = minecraft_path
        .join(ASSETS_PATH)
        .join(OBJECTS_PATH);

    for obj in objects {
        println!("{:?}", obj);
        if let Some(parent) = obj.get_path().parent() {
            let obj_parent_dir = objs_dir.join(parent);
            println!("creating parent for {:?}", obj_parent_dir);
            std::fs::create_dir_all(&obj_parent_dir)
                .io_context(|| format!("Couldn't create {obj_parent_dir:?}"))
                .inspect_err(|e| error!("{}", e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn create_indexes_on_fresh_dir() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let resources = Resources {
            objects: Default::default(),
        };
        create_indexes(dir.path(), "17.json", &resources).await?;
        let written = std::fs::read_to_string(
            dir.path()
                .join("assets/indexes/17.json"),
        )?;
        assert_eq!(written, serde_json::to_string(&resources)?);
        Ok(())
    }

    #[test]
    fn get_assets_objects_builds_expected_paths_urls_and_hashes() {
        let hash = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678".to_owned();
        let mut resources = Resources {
            objects: Default::default(),
        };
        resources.objects.insert(
            "minecraft/sounds/click.ogg".to_owned(),
            ObjectData {
                hash: hash.clone(),
                size: 256,
            },
        );

        let items: Vec<DownloadableObject> =
            get_assets_objects(Path::new("/mc"), resources).collect();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].path,
            PathBuf::from(format!("/mc/assets/objects/a1/{hash}"))
        );
        assert_eq!(
            items[0].url,
            format!("https://resources.download.minecraft.net/a1/{hash}")
        );
        assert!(matches!(items[0].hash, Some(HashType::Sha1(ref h)) if h == &hash));
    }

    #[test]
    fn create_assets_folders_creates_index_and_object_prefix_dirs() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let objs = [
            ObjectData {
                hash: "ab11223344556677889900aabbccddeeff001122".into(),
                size: 10,
            },
            ObjectData {
                hash: "cd99887766554433221100ffeeddccbbaa221100".into(),
                size: 20,
            },
        ];

        create_assets_folders(dir.path(), objs.iter())?;

        assert!(
            dir.path()
                .join("assets/indexes")
                .is_dir()
        );
        assert!(
            dir.path()
                .join("assets/objects")
                .is_dir()
        );
        assert!(
            dir.path()
                .join("assets/objects/ab")
                .is_dir(),
            "expected assets/objects/ab directory to exist"
        );
        assert!(
            dir.path()
                .join("assets/objects/cd")
                .is_dir(),
            "expected assets/objects/cd directory to exist"
        );
        Ok(())
    }
}
