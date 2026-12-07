use std::collections::HashMap;
use std::fs::create_dir_all;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use futures_util::StreamExt;
use futures_util::future::join_all;
use futures_util::stream::FuturesUnordered;
use log::{error, info};
use rayon::iter::{ParallelBridge, ParallelIterator};
use reqwest::Response;
use sha1::Digest;
use tokio::io::AsyncWriteExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

use super::{DownloadState, DownloadableObject, FileDownloader, HashType, ProgressStatus};
use crate::common::hash::bytes_to_hex;
use crate::config::{DownloaderConfig, num_threads};
use crate::error::{Result, UraniumError};

const BUFFER_SIZER: usize = 1024 * 512;
const MAX_RETRIES: u8 = 3;
const DEFAULT_CHUNK_SIZE: usize = 32;

/// Legacy chunked implementation of `FileDownloader`.
///
/// Manages a pool of download tasks, ensuring that a limited number of
/// requests are active at any given time.
#[deprecated(note = "Use `Downloader` instead")]
pub struct LegacyDownloader {
    // Queue of files to download. `cursor` divides dispatched vs. pending.
    files: Vec<DownloadableObject>,
    requester: reqwest::Client,
    // Index of the first not-yet-dispatched file in `files`.
    cursor: usize,
    // Semaphore limiting concurrent download tasks to `num_threads()`.
    s: Arc<Semaphore>,
    // In-flight download tasks.
    tasks: FuturesUnordered<JoinHandle<Result<()>>>,
    // Retry count per URL — entries > `MAX_RETRIES` are silently dropped.
    retries: HashMap<String, u8>,
}

#[allow(deprecated)]
impl FileDownloader for LegacyDownloader {
    fn new() -> Self {
        Self::from_config(DownloaderConfig::default())
    }

    async fn progress(&mut self) -> Result<ProgressStatus> {
        while self.cursor != self.files.len() && self.s.available_permits() > 0 {
            self.make_requests().await?;
        }

        let Some(task) = self.tasks.next().await else {
            return Ok(ProgressStatus::Finished {
                completed: self.len(),
                failed: vec![],
            });
        };

        match task? {
            Err(UraniumError::FilesDontMatch(objects)) => {
                let mut exhausted = Vec::new();
                for obj in objects {
                    let entry = self
                        .retries
                        .entry(obj.url.clone())
                        .or_insert(0);
                    *entry += 1;
                    if *entry > MAX_RETRIES {
                        error!("Giving up on {:?} after {MAX_RETRIES} retries", obj.path);
                        exhausted.push(obj);
                    } else {
                        self.files.push(obj);
                    }
                }
                if !exhausted.is_empty() {
                    return Err(UraniumError::FilesDontMatch(exhausted.into_boxed_slice()));
                }
            }
            Err(e) => return Err(e),
            Ok(_) => {}
        }

        Ok(ProgressStatus::InProgress {
            active: self.tasks.len(),
            queued: self.requests_left(),
            completed: self.cursor,
            failed: 0,
        })
    }

    /// Returns how many requests are left.
    fn requests_left(&self) -> usize {
        self.files.len() - self.cursor + self.tasks.len()
    }

    /// Returns how many files are in the files vector. The already downloaded
    /// files are also taking into account.
    fn len(&self) -> usize {
        self.files.len()
    }

    /// Add an object to the files vector.
    fn add_object(&mut self, obj: DownloadableObject) {
        self.files.push(obj);
    }

    fn add_objects<T>(&mut self, objs: T)
    where
        T: IntoIterator<Item = DownloadableObject>,
    {
        self.files.extend(objs);
    }
}

#[allow(deprecated)]
impl LegacyDownloader {
    /// Creates a new `LegacyDownloader` with explicit `config`.
    pub fn from_config(config: DownloaderConfig) -> Self {
        let permits = config.max_concurrent();
        info!("{permits} available permits");
        LegacyDownloader {
            files: vec![],
            requester: reqwest::Client::new(),
            cursor: 0,
            s: Arc::new(Semaphore::new(permits)),
            tasks: FuturesUnordered::new(),
            retries: HashMap::new(),
        }
    }

    /// Creates a new `LegacyDownloader` using the global thread limit
    /// (deprecated). Prefer `from_config`.
    pub fn with_global_threads() -> Self {
        Self::from_config(DownloaderConfig::new(num_threads()))
    }

    /// Improved semaphore acquisition with proper error handling
    async fn acquire_semaphore(&self) -> Result<OwnedSemaphorePermit> {
        self.s
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| UraniumError::other(format!("Failed to acquire semaphore: {e}")))
    }

    async fn get_next_chunk(&mut self) -> Vec<DownloadableObject> {
        let remaining = self.files.len() - self.cursor;
        if remaining == 0 {
            return vec![];
        }
        let chunk_size = DEFAULT_CHUNK_SIZE.min(remaining);

        let to_download: Vec<_> = self.files[self.cursor..]
            .iter()
            .take(chunk_size)
            .par_bridge()
            .filter(|obj| !matches!(verify_file_hash(&obj.path, &obj.hash), Ok(Some(true))))
            .cloned()
            .collect();

        self.cursor += chunk_size;
        let skipped = chunk_size - to_download.len();
        if skipped != 0 {
            info!("Skipping {} objs, already exists and hash matches", skipped);
        }
        to_download
    }

    async fn make_requests(&mut self) -> Result<DownloadState> {
        let chunk = self.get_next_chunk().await;
        let chunk_len = chunk.len();
        if chunk.is_empty() {
            return Ok(DownloadState::Completed);
        }

        let sem = self
            .acquire_semaphore()
            .await?;
        let client = self.requester.clone();
        let task = tokio::spawn(download_and_write(chunk, client, sem));
        self.tasks.push(task);

        info!("Pushing new task with {} objects", chunk_len);
        Ok(DownloadState::MakingRequests)
    }
}

async fn download_and_write(
    objects: Vec<DownloadableObject>,
    requester: reqwest::Client,
    _sem: OwnedSemaphorePermit,
) -> Result<()> {
    let tasks = objects
        .into_iter()
        .map(|obj| async {
            let response = match requester
                .get(&obj.url)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    error!("Request to {} failed: {e}", obj.url);
                    return Err(UraniumError::FileNotMatch(obj));
                }
            };

            download_single_file(response, obj).await
        });

    let errors: Box<[DownloadableObject]> = join_all(tasks)
        .await
        .into_iter()
        .flat_map(|e| match e {
            Err(UraniumError::FileNotMatch(obj)) => Some(obj),
            Err(error) => {
                error!("Error with the response: {}", error);
                None
            }
            _ => None,
        })
        .collect();

    if !errors.is_empty() {
        return Err(UraniumError::FilesDontMatch(errors));
    }

    info!("Chunk wrote successfully!");
    Ok(())
}

/// Returns:
/// - `Ok(Some(true))` — file exists and hash matches
/// - `Ok(Some(false))` — file exists but hash doesn't match
/// - `Ok(None)` — no hash provided, can't verify
/// - `Err(e)` — IO error reading the file
fn verify_file_hash(path: &Path, expected_hash: &Option<HashType>) -> Result<Option<bool>> {
    if !path.exists() {
        return Ok(None);
    }

    let Some(HashType::Sha1(expected)) = expected_hash else {
        return Ok(None);
    };

    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha1::Sha1::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let actual = bytes_to_hex(&hasher.finalize());

    Ok(Some(&actual == expected))
}

async fn download_single_file(response: Response, obj: DownloadableObject) -> Result<()> {
    if !response.status().is_success() {
        error!(
            "{} returned status {} for {:?}",
            obj.url,
            response.status(),
            obj.path
        );
        return Err(UraniumError::FileNotMatch(obj));
    }

    let expected_size = response.content_length();
    let mut bytes_stream = response.bytes_stream();
    if let Some(parent) = obj.path.parent()
        && let Err(e) = create_dir_all(parent)
    {
        error!("Can not create directories for {:?}: {}", obj.path, e);
        return Err(UraniumError::FileNotMatch(obj));
    }

    let file = match tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&obj.path)
        .await
    {
        Err(e) => {
            error!("Can not open {:?}: {}", obj.path, e);
            return Err(UraniumError::FileNotMatch(obj));
        }
        Ok(f) => f,
    };

    let mut file = tokio::io::BufWriter::with_capacity(BUFFER_SIZER, file);

    let mut total = 0;
    let mut hasher = sha1::Sha1::new();

    while let Some(item) = bytes_stream.next().await {
        let chunk = match item {
            Err(e) => {
                error!("Error reading stream for {:?}: {}", obj.path, e);
                return Err(UraniumError::FileNotMatch(obj));
            }
            Ok(c) => c,
        };
        match file.write_all(&chunk).await {
            Err(e) => {
                error!("Can not write in {:?}: {}", obj.path, e);
                return Err(UraniumError::FileNotMatch(obj));
            }
            Ok(_) => total += chunk.len(),
        };
        hasher.update(chunk);
    }

    if let Err(e) = file.flush().await {
        error!("Can not flush {:?}: {}", obj.path, e);
        return Err(UraniumError::FileNotMatch(obj));
    }
    let file_hash = bytes_to_hex(&hasher.finalize());

    let hash_ok = obj
        .hash
        .as_ref()
        .is_none_or(|x| match x {
            HashType::Sha1(h) => h == &file_hash,
        });
    let size_ok = expected_size.is_none_or(|expected| total == expected as usize);

    if hash_ok && size_ok {
        Ok(())
    } else {
        error!("{:?}'s hash doesn't match!", obj.path);
        Err(UraniumError::FileNotMatch(obj))
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn verify_file_hash_none_for_missing_file() {
        let result = verify_file_hash(
            &PathBuf::from("/nonexistent/path/file.jar"),
            &Some(HashType::Sha1("abc".into())),
        );
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn verify_file_hash_none_when_no_hash_provided() {
        let result = verify_file_hash(&PathBuf::from("/nonexistent/path/file.jar"), &None);
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn verify_file_hash_true_for_matching_sha1() -> crate::test_support::TestResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ok.bin");
        let payload = b"uranium-test-payload";
        std::fs::write(&path, payload)?;

        let expected = crate::test_support::sha1_hex(payload);
        let res = verify_file_hash(&path, &Some(HashType::Sha1(expected)))?;
        assert_eq!(res, Some(true));
        Ok(())
    }

    #[test]
    fn verify_file_hash_false_for_mismatched_sha1() -> crate::test_support::TestResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("bad.bin");
        std::fs::write(&path, b"actual-bytes")?;

        let res = verify_file_hash(
            &path,
            &Some(HashType::Sha1(
                "0000000000000000000000000000000000000000".into(),
            )),
        )?;
        assert_eq!(res, Some(false));
        Ok(())
    }

    #[test]
    fn verify_file_hash_none_for_existing_file_without_hash() -> crate::test_support::TestResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nohash.bin");
        std::fs::write(&path, b"some-data")?;

        let res = verify_file_hash(&path, &None)?;
        assert_eq!(res, None);
        Ok(())
    }

    #[test]
    fn downloader_from_config_starts_empty_and_tracks_added_objects() {
        let mut dl = LegacyDownloader::from_config(DownloaderConfig::new(4));
        assert!(dl.is_empty());
        assert_eq!(dl.len(), 0);
        assert_eq!(dl.requests_left(), 0);

        dl.add_objects([
            DownloadableObject::new("https://example.com/1", Path::new("/tmp/1"), None),
            DownloadableObject::new("https://example.com/2", Path::new("/tmp/2"), None),
        ]);
        assert!(!dl.is_empty());
        assert_eq!(dl.len(), 2);
        assert_eq!(dl.requests_left(), 2);
    }

    #[tokio::test]
    async fn downloader_progress_on_empty_returns_finished() -> crate::test_support::TestResult<()>
    {
        let mut dl = LegacyDownloader::from_config(DownloaderConfig::new(2));
        let status = dl.progress().await?;
        assert!(matches!(
            status,
            ProgressStatus::Finished {
                completed: 0,
                ref failed
            } if failed.is_empty()
        ));
        Ok(())
    }

    #[tokio::test]
    async fn downloader_get_next_chunk_skips_already_valid_files()
    -> crate::test_support::TestResult<()> {
        let dir = tempfile::tempdir()?;
        let valid_path = dir.path().join("valid.jar");
        let missing_path = dir.path().join("missing.jar");
        let bytes = b"already-downloaded";
        std::fs::write(&valid_path, bytes)?;

        let mut dl = LegacyDownloader::from_config(DownloaderConfig::new(2));
        dl.add_objects([
            DownloadableObject::new(
                "https://example.com/valid.jar",
                &valid_path,
                Some(HashType::Sha1(crate::test_support::sha1_hex(bytes))),
            ),
            DownloadableObject::new(
                "https://example.com/missing.jar",
                &missing_path,
                Some(HashType::Sha1(
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                )),
            ),
        ]);

        let chunk = dl.get_next_chunk().await;
        assert_eq!(chunk.len(), 1);
        assert_eq!(chunk[0].path, missing_path);
        assert_eq!(dl.cursor, 2);
        Ok(())
    }
}
