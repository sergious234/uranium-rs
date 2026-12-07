use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use mine_data_structs::minecraft::{
    Arguments, Artifact, AssetIndex, DownloadData, JavaVersion, Library, LibraryDownloads, Root,
};
use sha1::{Digest, Sha1};
use zip::write::SimpleFileOptions;

use crate::common::hash::bytes_to_hex;
use crate::engine::{DownloadableObject, FileDownloader, ProgressStatus};
use crate::error::{Result, UraniumError};

pub type TestResult<T> = core::result::Result<T, Box<dyn std::error::Error>>;

/// In-memory `FileDownloader` fake for offline Tier 1 unit tests.
///
/// Drains one queued object per `progress()` call so multi-step polling is
/// exercised without performing any network I/O.
pub(crate) struct FakeDownloader {
    pub objects: Vec<DownloadableObject>,
    cursor: usize,
    write_files: bool,
    fail_message: Option<String>,
    pub progress_calls: usize,
}

impl FakeDownloader {
    pub(crate) fn writing_files(mut self) -> Self {
        self.write_files = true;
        self
    }

    pub(crate) fn failing_with(mut self, message: impl Into<String>) -> Self {
        self.fail_message = Some(message.into());
        self
    }
}

impl FileDownloader for FakeDownloader {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
            cursor: 0,
            write_files: false,
            fail_message: None,
            progress_calls: 0,
        }
    }

    async fn progress(&mut self) -> Result<ProgressStatus> {
        self.progress_calls += 1;

        if let Some(msg) = &self.fail_message {
            return Err(UraniumError::other(msg.clone()));
        }

        if self.cursor >= self.objects.len() {
            return Ok(ProgressStatus::Finished {
                completed: self.cursor,
                failed: Vec::new(),
            });
        }

        let obj = &self.objects[self.cursor];
        if self.write_files {
            if let Some(parent) = obj.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&obj.path, b"fake-downloaded-bytes")?;
        }
        self.cursor += 1;

        if self.cursor >= self.objects.len() {
            Ok(ProgressStatus::Finished {
                completed: self.cursor,
                failed: Vec::new(),
            })
        } else {
            Ok(ProgressStatus::InProgress {
                active: 0,
                queued: self.objects.len() - self.cursor,
                completed: self.cursor,
                failed: 0,
            })
        }
    }

    fn requests_left(&self) -> usize {
        self.objects
            .len()
            .saturating_sub(self.cursor)
    }

    fn len(&self) -> usize {
        self.objects.len()
    }

    fn add_object(&mut self, obj: DownloadableObject) {
        self.objects.push(obj);
    }
}

/// Computes lowercase SHA-1 hex digest for in-memory bytes.
pub(crate) fn sha1_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    bytes_to_hex(&hasher.finalize())
}

/// Writes a zip archive with the given `(relative_path, content)` entries.
pub(crate) fn write_zip(path: &Path, entries: &[(&str, &[u8])]) -> TestResult<()> {
    let file = std::fs::File::create(path)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default();

    for (name, content) in entries {
        writer.start_file(*name, options)?;
        writer.write_all(content)?;
    }

    writer.finish()?;
    Ok(())
}

/// Builds a minimal Minecraft `Root` manifest for offline tests.
pub(crate) fn dummy_root(
    id: &str,
    client_download: Option<DownloadData>,
    libraries: Box<[Library]>,
    asset_index: AssetIndex,
) -> Root {
    let mut downloads = HashMap::new();
    if let Some(client) = client_download {
        downloads.insert("client".to_owned(), client);
    }
    Root {
        arguments: Arguments {
            game: Box::new([]),
            jvm: Box::new([]),
        },
        asset_index,
        assets: id.into(),
        downloads,
        id: id.into(),
        java_version: JavaVersion {
            component: "java-runtime-test".into(),
            major_version: 21,
        },
        libraries,
        inherits_from: None,
        main_class: "net.minecraft.client.main.Main".into(),
        version_type: "release".into(),
    }
}

/// Builds a minimal `Library` with a single artifact entry.
pub(crate) fn dummy_library(name: &str, path: &str, sha1: &str) -> Library {
    Library {
        name: name.into(),
        downloads: Some(LibraryDownloads {
            artifact: Artifact {
                path: PathBuf::from(path),
                sha1: sha1.into(),
                size: 100,
                url: "https://example.com/lib.jar".into(),
            },
            classifiers: None,
        }),
        rules: None,
    }
}
