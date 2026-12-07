use std::path::{Path, PathBuf};

use log::{error, info, warn};
use mine_data_structs::minecraft::{
    AssetIndex, DownloadData, Library, ObjectData, Resources, Root,
};
use rayon::iter::{ParallelBridge, ParallelIterator};

use super::super::list_instances;
use crate::common::hash::rinth_hash;
use crate::error::{Result, UraniumError};
use crate::minecraft::client;
use crate::minecraft::verify::types::VersionCheckResult;

const ASSETS_PATH: &str = "assets/";
const OBJECTS_PATH: &str = "objects";

pub struct InstallationVerifier {
    minecraft_path: PathBuf,
    minecraft_instance: Root,
    resources: Resources,
}

impl InstallationVerifier {
    pub async fn new(minecraft_dir: &Path, version_id: &str) -> Result<Self> {
        let instances = list_instances().await?;
        let instance_url = instances
            .get_instance_url(version_id)
            .ok_or(UraniumError::Other(format!(
                "Version {version_id} doesn't exist"
            )))?;
        let requester = reqwest::Client::new();
        let minecraft_instance: Root = requester
            .get(instance_url)
            .send()
            .await?
            .json()
            .await?;
        let resources: Resources = requester
            .get(
                &minecraft_instance
                    .asset_index
                    .url,
            )
            .send()
            .await?
            .json::<Resources>()
            .await?;
        Ok(Self {
            minecraft_path: minecraft_dir.to_path_buf(),
            minecraft_instance,
            resources,
        })
    }

    pub fn verify(&self) -> VersionCheckResult<'_> {
        let libs = self.verify_libs();
        let objects = self.verify_objects();
        let index = self.very_index();
        let client = self.verify_client();
        info!("Wrong files: {}", libs.len() + objects.len());
        if let Some(index) = index {
            info!("Wrong index: {}", index.id);
        }
        if let Some(client) = client {
            info!("Wrong client: {}", client.sha1);
        }
        VersionCheckResult {
            objects,
            libs,
            index,
            client,
        }
    }

    fn verify_client(&self) -> Option<&DownloadData> {
        let client_path = self
            .minecraft_path
            .join("versions")
            .join(&self.minecraft_instance.id)
            .join(
                self.minecraft_instance
                    .id
                    .clone()
                    + ".jar",
            );

        let client = self
            .minecraft_instance
            .downloads
            .get("client");

        if client.is_none() {
            error!(
                "There is no \"client\" key in the downloads Map, {:#?}",
                self.minecraft_instance
                    .downloads
            );
            return None;
        }

        let client = client.unwrap();

        if !client_path.exists() {
            error!("Client doesn't exist: {client_path:?}");
            Some(client)
        } else if let Ok(false) = verify_file_hash(&client_path, &client.sha1) {
            error!("Wrong hash for {:?}, {}", client_path, client.sha1);
            Some(client)
        } else {
            None
        }
    }

    fn very_index(&self) -> Option<&AssetIndex> {
        let index = &self
            .minecraft_instance
            .asset_index;
        let index_path = self
            .minecraft_path
            .join(ASSETS_PATH)
            .join("indexes")
            .join(&index.id)
            .with_extension("json");

        if !index_path.exists() {
            error!("There is no index");
            return Some(index);
        }
        use std::fs;
        let data = fs::read_to_string(&index_path)
            .ok()?
            .replace(":", ": ")
            .replace(",", ", ");
        use sha1::{Digest, Sha1};
        let mut hasher = Sha1::new();
        hasher.update(data.as_bytes());
        let h = format!("{:x}", hasher.finalize());
        if index.sha1 != h {
            println!("Wrong hash for {:?}, {}-{}", index_path, index.sha1, h);
            error!("Wrong hash for {:?}, {}-{}", index_path, index.sha1, h);
            return Some(index);
        }
        None
    }

    fn verify_libs(&self) -> Box<[&Library]> {
        let os_libs = self
            .minecraft_instance
            .libraries
            .iter()
            .filter(|l| l.applies());
        let raw_data = os_libs.filter_map(|lib| {
            lib.downloads
                .as_ref()
                .map(|d| (&d.artifact.path, &d.artifact.sha1, lib))
        });
        let fixed_data = raw_data.map(|(path, sha1, lib)| {
            (
                self.minecraft_path
                    .join("libraries")
                    .join(path),
                sha1,
                lib,
            )
        });
        let bad_objects: Vec<_> = fixed_data
            .par_bridge()
            .filter_map(|(lib_path, hash, lib)| {
                match verify_file_hash(&lib_path, hash) {
                    Ok(false) => {
                        error!("Wrong hash for {lib_path:?}, {hash}");
                        Some(lib)
                    },
                    Err(e) => {
                        error!("There was an error verifying {lib_path:?}: {e}");
                        Some(lib)
                    }
                    _ => None,
                }

                // if let Ok(false) = verify_file_hash(&lib_path, hash) {
                //     error!("Wrong hash for {lib_path:?}, {hash}");
                //     Some(lib)
                // } else {
                //     None
                // }
            })
            .collect();
        Box::from(bad_objects)
    }

    fn verify_objects(&self) -> Box<[&ObjectData]> {
        use rayon::prelude::*;
        let base = self
            .minecraft_path
            .join(ASSETS_PATH)
            .join(OBJECTS_PATH);
        let bad_objects = self
            .resources
            .objects
            .par_iter()
            .flat_map(|(_, data)| {
                let object_path = base.join(data.get_path());
                match verify_file_hash(&object_path, &data.hash) {
                    Ok(false) => {
                        warn!("Wrong hash for {object_path:?}, {}", data.hash);
                        Some(data)
                    }
                    Err(e) => {
                        error!("Error verifying: {}", e);
                        Some(data)
                    }
                    _ => None,
                }
            })
            .collect::<Vec<&ObjectData>>();
        bad_objects.into_boxed_slice()
    }
}

fn verify_file_hash(file_path: &Path, expected_hash: &str) -> Result<bool> {
    if !file_path.exists() {
        return Err(UraniumError::FileNotFound(
            file_path
                .to_string_lossy()
                .to_string(),
        ));
    }
    let actual_hash = rinth_hash(file_path)?;
    Ok(actual_hash.to_lowercase() == expected_hash.to_lowercase())
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::test_support::{TestResult, dummy_library, dummy_root, sha1_hex};

    struct Fixture {
        dir: tempfile::TempDir,
        verifier: InstallationVerifier,
        client_path: PathBuf,
        lib_path: PathBuf,
        object_path: PathBuf,
        index_path: PathBuf,
    }

    fn build_valid_installation() -> TestResult<Fixture> {
        let dir = tempfile::tempdir()?;
        let root_dir = dir.path();

        // Client jar
        let client_bytes = b"fake-client-jar";
        let client_sha1 = sha1_hex(client_bytes);
        let client_path = root_dir.join("versions/1.21/1.21.jar");
        std::fs::create_dir_all(client_path.parent().unwrap())?;
        std::fs::write(&client_path, client_bytes)?;

        // Library jar
        let lib_bytes = b"fake-library-jar";
        let lib_sha1 = sha1_hex(lib_bytes);
        let lib_rel = "org/example/lib/1.0/lib-1.0.jar";
        let lib_path = root_dir
            .join("libraries")
            .join(lib_rel);
        std::fs::create_dir_all(lib_path.parent().unwrap())?;
        std::fs::write(&lib_path, lib_bytes)?;

        // Asset object
        let obj_bytes = b"fake-asset-object";
        let obj_sha1 = sha1_hex(obj_bytes);
        let object_path = root_dir
            .join("assets/objects")
            .join(&obj_sha1[..2])
            .join(&obj_sha1);
        std::fs::create_dir_all(object_path.parent().unwrap())?;
        std::fs::write(&object_path, obj_bytes)?;

        let mut resources = Resources {
            objects: Default::default(),
        };
        resources.objects.insert(
            "minecraft/sounds/a.ogg".to_owned(),
            ObjectData {
                hash: obj_sha1.clone(),
                size: obj_bytes.len(),
            },
        );

        // Asset index file on disk (hash matches Mojang's spaced JSON format)
        let index_json = serde_json::to_string(&resources)?;
        let spaced_index_json = index_json
            .replace(":", ": ")
            .replace(",", ", ");
        let index_sha1 = sha1_hex(spaced_index_json.as_bytes());
        let index_path = root_dir.join("assets/indexes/17.json");
        std::fs::create_dir_all(index_path.parent().unwrap())?;
        std::fs::write(&index_path, &index_json)?;

        let asset_index = AssetIndex {
            id: "17".into(),
            sha1: index_sha1,
            size: index_json.len(),
            total_size: obj_bytes.len() as u128,
            url: "https://example.com/17.json".into(),
        };

        let minecraft_instance = dummy_root(
            "1.21",
            Some(DownloadData {
                sha1: client_sha1,
                size: client_bytes.len(),
                url: "https://example.com/client.jar".into(),
            }),
            Box::new([dummy_library("org.example:lib:1.0", lib_rel, &lib_sha1)]),
            asset_index,
        );

        let verifier = InstallationVerifier {
            minecraft_path: root_dir.to_path_buf(),
            minecraft_instance,
            resources,
        };

        Ok(Fixture {
            dir,
            verifier,
            client_path,
            lib_path,
            object_path,
            index_path,
        })
    }

    #[test]
    fn verify_reports_zero_problems_for_valid_installation() -> TestResult<()> {
        let f = build_valid_installation()?;
        let _keep = &f.dir;
        let res = f.verifier.verify();
        assert!(
            res.is_valid(),
            "expected valid installation, got {} problems (libs={}, objs={}, index={}, client={})",
            res.total_problems(),
            res.libs.len(),
            res.objects.len(),
            res.index.is_some(),
            res.client.is_some(),
        );
        Ok(())
    }

    #[test]
    fn verify_reports_missing_and_corrupt_client() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::remove_file(&f.client_path)?;
        assert!(
            f.verifier
                .verify()
                .client
                .is_some()
        );

        std::fs::write(&f.client_path, b"corrupted-client")?;
        assert!(
            f.verifier
                .verify()
                .client
                .is_some()
        );
        Ok(())
    }

    #[test]
    fn verify_reports_corrupt_library() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::write(&f.lib_path, b"corrupted-lib")?;
        let res = f.verifier.verify();
        assert_eq!(res.libs.len(), 1);
        Ok(())
    }

    #[test]
    fn verify_reports_missing_library() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::remove_file(&f.lib_path)?;
        let res = f.verifier.verify();
        assert_eq!(
            res.libs.len(),
            1,
            "missing library file should be reported as a problem"
        );
        Ok(())
    }

    #[test]
    fn verify_reports_corrupt_asset_object() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::write(&f.object_path, b"corrupted-asset")?;
        let res = f.verifier.verify();
        assert_eq!(res.objects.len(), 1);
        Ok(())
    }

    #[test]
    fn verify_reports_missing_asset_object() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::remove_file(&f.object_path)?;
        let res = f.verifier.verify();
        assert_eq!(
            res.objects.len(),
            1,
            "missing asset object should be reported as a problem"
        );
        Ok(())
    }

    #[test]
    fn verify_reports_missing_asset_index() -> TestResult<()> {
        let f = build_valid_installation()?;
        std::fs::remove_file(&f.index_path)?;
        let res = f.verifier.verify();
        assert!(res.index.is_some());
        Ok(())
    }
}

#[cfg(feature = "integration-tests")]
#[cfg(test)]
mod tests {
    use std::sync::{Arc, Condvar, LazyLock, Mutex};

    use super::*;
    use crate::{
        common::constants::TEMP_DIR,
        engine::{Downloader, FileDownloader},
        minecraft::MinecraftDownloader,
    };

    static PAIR: LazyLock<Arc<(Mutex<bool>, Condvar)>> =
        LazyLock::new(|| Arc::new((Mutex::new(false), Condvar::new())));

    const VERSION: &str = "1.21.1";

    #[tokio::test]
    async fn a_download_minecraft() -> Result<()> {
        let (lock, cvar) = &*(PAIR.clone());
        let mut downloader = MinecraftDownloader::<Downloader>::init(TEMP_DIR.as_path(), VERSION)
            .await
            .unwrap();
        let _ = downloader.start().await;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
        Ok(())
    }

    #[tokio::test]
    async fn check_file() {
        let (lock, cvar) = &*(PAIR.clone());
        let mut started = lock.lock().unwrap();
        while !*started {
            started = cvar.wait(started).unwrap();
        }
        let checker = InstallationVerifier::new(&TEMP_DIR, VERSION)
            .await
            .unwrap();
        let result = checker.verify();
        assert_eq!(result.total_problems(), 0);
    }

    #[tokio::test]
    async fn check_missing_client() {
        let (lock, cvar) = &*(PAIR.clone());
        let mut started = lock.lock().unwrap();
        while !*started {
            started = cvar.wait(started).unwrap();
        }
        let checker = InstallationVerifier::new(&TEMP_DIR, VERSION)
            .await
            .unwrap();
        let client_path = TEMP_DIR
            .join("versions")
            .join(VERSION)
            .join(format!("{VERSION}.jar"));
        if let Err(e) = std::fs::remove_file(&client_path) {
            panic!("Could not remove {client_path:?}: {e}");
        }
        let result = checker.verify();
        assert_eq!(result.total_problems(), 1);
    }
}
