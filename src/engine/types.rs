use std::path::{Path, PathBuf};

use mine_data_structs::minecraft::{AssetIndex, Library, ObjectData};

use crate::error::Result;

/// A trait for asynchronous file downloading.
///
/// This trait provides a generic interface that allows different downloader
/// implementations to be used interchangeably. This promotes a flexible and
/// modular design.
#[allow(async_fn_in_trait)]
pub trait FileDownloader {
    /// Builds a new struct.
    fn new() -> Self;

    /// This method is responsible for managing the progress of downloads and
    /// tasks in the Uranium library.
    ///
    /// It returns the current `ProgressStatus`, which represents the state of
    /// the download process.
    ///
    /// If there are pending `DownloadableObject`s and the number of active
    /// tasks is less than the maximum allowed threads, this method will make
    /// additional requests to fetch data.
    ///
    /// If there are active tasks, it will check their status and handle
    /// completed tasks accordingly.
    ///
    /// # Errors
    ///
    /// This method can return an error of type `UraniumError` in the following
    /// cases:
    ///
    /// - If there is an error while making requests or processing tasks.
    ///
    /// # Returns
    ///
    /// This method returns a `Result<ProgressStatus, UraniumError>`, where
    /// `ProgressStatus` represents the current state of the download process,
    /// and `UraniumError` is the error type that occurs in case of failure.
    async fn progress(&mut self) -> Result<ProgressStatus>;

    /// Calls `Self::progress()` repeatedly until `ProgressStatus::Finished`.
    async fn start(&mut self) -> Result<()> {
        loop {
            match self.progress().await {
                Err(e) => return Err(e),
                Ok(ProgressStatus::Finished { .. }) => return Ok(()),
                Ok(_) => {}
            }
        }
    }

    /// Return how many requests are left.
    ///
    /// This method is important when it comes to know the % of the
    /// already downloaded files.
    fn requests_left(&self) -> usize;

    /// Return the total number of jobs the downloader has to do. This takes
    /// into account the finished jobs (either completed or failed jobs) plus
    /// queued jobs
    fn len(&self) -> usize;

    /// Adds a single `DownloadableObject` to the downloader's queue.
    ///
    /// This method allows you to dynamically add new download tasks to an
    /// existing downloader instance. The object will be queued for download
    /// and processed according to the downloader's scheduling logic.
    fn add_object(&mut self, obj: DownloadableObject);

    /// Adds multiple `DownloadableObject`s to the downloader's queue.
    ///
    /// This is a convenience method that accepts any iterator of
    /// `DownloadableObject`s and adds them all to the download queue.
    /// Internally, it calls `add_object` for each item in the iterator.
    fn add_objects<T>(&mut self, objs: T)
    where
        T: IntoIterator<Item = DownloadableObject>,
    {
        objs.into_iter()
            .for_each(|f| self.add_object(f));
    }

    /// Returns `true` if the downloader has no downloadable objects.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug)]
pub enum ProgressStatus {
    InProgress {
        active: usize,
        queued: usize,
        completed: usize,
        failed: usize,
    },
    Finished {
        completed: usize,
        failed: Vec<(usize, String)>,
    },
}

/// Indicates the state of the downloader
#[derive(Debug)]
pub enum DownloadState {
    MakingRequests,
    Downloading,
    Completed,
}

// TODO! : Add Sha5
/// Indicates which hash the file uses for verification.
#[derive(Debug, Clone)]
pub enum HashType {
    Sha1(String),
}

/// Simple struct with the necessary data to download a file
///
/// Fields:
/// - url : http://somerandomurl.com
/// - name: my_filename.whatever
/// - path: /path/to/something/mods
///
/// The join between path and name MUST result in the final path e.g:
///
/// `name`: MyMinecraftMod.jar <br>
/// `path`: /home/sergio/.minecraft/Fabric1.18/mods/
#[derive(Debug, Clone)]
pub struct DownloadableObject {
    pub url: String,
    pub path: PathBuf,
    pub hash: Option<HashType>,
}

impl DownloadableObject {
    pub fn new(url: &str, path: &Path, hash: Option<HashType>) -> Self {
        Self {
            url: url.to_owned(),
            path: path.to_owned(),
            hash,
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.path
            .file_name()
            .and_then(|f| f.to_str())
    }
}

impl std::convert::From<&Library> for DownloadableObject {
    fn from(value: &Library) -> Self {
        let d = value
            .downloads
            .as_ref()
            .expect("Library must have downloads to convert to DownloadableObject\nYou shouldn't be here traveller");

        Self {
            url: d.artifact.url.clone(),
            hash: Some(HashType::Sha1(d.artifact.sha1.clone())),
            path: d.artifact.path.clone(),
        }
    }
}

impl std::convert::From<&ObjectData> for DownloadableObject {
    fn from(obj: &ObjectData) -> Self {
        Self {
            url: obj.get_link(),
            hash: Some(HashType::Sha1(obj.hash.clone())),
            path: obj.get_path(),
        }
    }
}

impl std::convert::From<&AssetIndex> for DownloadableObject {
    fn from(value: &AssetIndex) -> Self {
        let (url, path, hash) = (value.url.clone(), value.id.clone(), value.sha1.clone());
        Self {
            url,
            hash: Some(HashType::Sha1(hash)),
            path: path.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use mine_data_structs::minecraft::{
        Artifact, AssetIndex, Library, LibraryDownloads, ObjectData,
    };

    use super::*;

    #[test]
    fn from_library_with_downloads() {
        let lib = Library {
            name: "org.example:test:1.0".into(),
            downloads: Some(LibraryDownloads {
                artifact: Artifact {
                    path: PathBuf::from("org/example/test/1.0/test.jar"),
                    sha1: "abcdef1234567890".into(),
                    size: 1024,
                    url: "https://example.com/test.jar".into(),
                },
                classifiers: None,
            }),
            rules: None,
        };

        let obj = DownloadableObject::from(&lib);
        assert_eq!(obj.url, "https://example.com/test.jar");
        assert_eq!(obj.path, PathBuf::from("org/example/test/1.0/test.jar"));
        assert!(matches!(obj.hash, Some(HashType::Sha1(ref h)) if h == "abcdef1234567890"));
    }

    #[test]
    fn from_object_data_constructs_correctly() {
        let data = ObjectData {
            hash: "a1b2c3d4e5f6a7b8c9d0".into(),
            size: 512,
        };

        let obj = DownloadableObject::from(&data);
        assert_eq!(
            obj.url,
            "https://resources.download.minecraft.net/a1/a1b2c3d4e5f6a7b8c9d0"
        );
        assert_eq!(obj.path, PathBuf::from("a1/a1b2c3d4e5f6a7b8c9d0"));
        assert!(matches!(obj.hash, Some(HashType::Sha1(ref h)) if h == "a1b2c3d4e5f6a7b8c9d0"));
    }

    #[test]
    fn from_asset_index_uses_id_as_path() {
        let index = AssetIndex {
            id: "19".into(),
            sha1: "fff000fff000".into(),
            size: 4096,
            total_size: 100_000,
            url: "https://example.com/index.json".into(),
        };

        let obj = DownloadableObject::from(&index);
        assert_eq!(obj.url, "https://example.com/index.json");
        assert_eq!(obj.path, PathBuf::from("19"));
        assert!(matches!(obj.hash, Some(HashType::Sha1(ref h)) if h == "fff000fff000"));
    }

    #[test]
    fn downloadable_object_name_returns_filename() {
        let obj = DownloadableObject::new(
            "https://example.com/test.jar",
            &PathBuf::from("/some/path/test.jar"),
            None,
        );
        assert_eq!(obj.name(), Some("test.jar"));
    }

    #[test]
    fn downloadable_object_name_on_dir_returns_none() {
        // "/" has no file_name → None, while "/some/path/" would return
        // Some("path")
        let obj = DownloadableObject::new("https://example.com/test", &PathBuf::from("/"), None);
        assert!(obj.name().is_none());
    }

    #[test]
    #[should_panic(expected = "Library must have downloads")]
    fn from_library_without_downloads_panics() {
        let lib = Library {
            name: "empty:lib:1.0".into(),
            downloads: None,
            rules: None,
        };
        let _ = DownloadableObject::from(&lib);
    }

    #[test]
    fn downloadable_object_new_sets_fields() {
        let obj = DownloadableObject::new(
            "https://example.com/file.txt",
            &PathBuf::from("/tmp/file.txt"),
            Some(HashType::Sha1("deadbeef".into())),
        );
        assert_eq!(obj.url, "https://example.com/file.txt");
        assert_eq!(obj.path, PathBuf::from("/tmp/file.txt"));
        assert!(matches!(obj.hash, Some(HashType::Sha1(ref h)) if h == "deadbeef"));
    }
}
