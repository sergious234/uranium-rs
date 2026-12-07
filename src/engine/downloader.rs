use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::{DownloadableObject, FileDownloader, HashType, ProgressStatus};
use crate::config::{DEFAULT_NTHREADS, DownloaderConfig, NTHREADS};

struct DownloadJob {
    pub id: usize,
    pub url: String,
    pub dest: PathBuf,
    #[allow(unused)]
    pub expected_bytes: Option<HashType>,
}

#[derive(Debug)]
enum WorkerEvent {
    #[allow(unused)]
    Completed {
        id: usize,
    },
    Failed {
        id: usize,
        error: String,
    },
}

pub struct Downloader {
    client: reqwest::Client,
    max_concurrency: usize,
    queue: VecDeque<DownloadJob>,

    completed_count: usize,
    active_jobs: usize,
    failed_jobs: Vec<(usize, String)>,

    event_tx: mpsc::UnboundedSender<WorkerEvent>,
    event_rx: mpsc::UnboundedReceiver<WorkerEvent>,
}

impl Downloader {
    /// Creates a new `Downloader` with explicit `config`.
    pub fn from_config(config: DownloaderConfig) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();

        Self {
            client: reqwest::Client::builder()
                .pool_max_idle_per_host(10)
                .http2_adaptive_window(true)
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(15))
                .build()
                .expect("failed to build HTTP client"),
            max_concurrency: config.max_concurrent(),
            queue: VecDeque::new(),
            completed_count: 0,
            active_jobs: 0,
            failed_jobs: vec![],
            event_tx: tx,
            event_rx: rx,
        }
    }

    fn spawn_task(&self, job: DownloadJob) {
        let client = self.client.clone();
        let tx = self.event_tx.clone();

        tokio::spawn(async move {
            let result = download_file(&client, &job).await;
            let event = match result {
                Ok(()) => WorkerEvent::Completed { id: job.id },
                Err(e) => WorkerEvent::Failed {
                    id: job.id,
                    error: e,
                },
            };
            // Ignore send error if Downloader was dropped (implicit
            // cancellation)
            let _ = tx.send(event);
        });
    }

    fn handle_event(&mut self, event: WorkerEvent) {
        self.active_jobs = self
            .active_jobs
            .saturating_sub(1);

        match event {
            WorkerEvent::Completed { .. } => self.completed_count += 1,
            WorkerEvent::Failed { id, error } => self
                .failed_jobs
                .push((id, error)),
        }
    }
}

async fn download_file(client: &reqwest::Client, job: &DownloadJob) -> Result<(), String> {
    let mut response = client
        .get(&job.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Error with job {} request: {}", job.url, e))?;

    // Write to a .part file first so partial downloads never corrupt final
    // targets
    let part_path = job
        .dest
        .with_extension("part");
    if let Some(parent) = part_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("Error creating path {:?}: {}", part_path, e))?;
    }

    let mut file = File::create(&part_path)
        .await
        .map_err(|e| format!("Error creating file {:?}: {}", part_path, e))?;

    // Stream chunks directly to disk without buffering the whole file in RAM
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| e.to_string())?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("Error writing chunk {:?}: {}", job.dest, e))?;
    }

    file.flush()
        .await
        .map_err(|e| format!("Error flushing file {:?}: {}", job.dest, e))?;

    // Atomically move .part to final destination
    tokio::fs::rename(&part_path, &job.dest)
        .await
        .map_err(|e| format!("Error renaming file {:?}: {}", job.dest, e))?;

    Ok(())
}

impl FileDownloader for Downloader {
    fn new() -> Self {
        let max_con: usize = NTHREADS
            .try_read()
            .map(|l| *l)
            .unwrap_or(DEFAULT_NTHREADS)
            + 8;

        Self::from_config(DownloaderConfig::new(max_con))
    }

    async fn progress(&mut self) -> crate::error::Result<ProgressStatus> {
        // 1. Drain all finished/failed events without blocking
        while let Ok(event) = self.event_rx.try_recv() {
            self.handle_event(event)
        }

        // 2. Fill available concurrency slots
        while self.active_jobs < self.max_concurrency {
            let Some(job) = self.queue.pop_front() else {
                break;
            };
            self.active_jobs += 1;
            self.spawn_task(job);
        }

        if self.queue.is_empty() && self.active_jobs == 0 {
            return Ok(ProgressStatus::Finished {
                completed: self.completed_count,
                failed: std::mem::take(&mut self.failed_jobs),
            });
        }
        // 3. Park at 0% CPU until at least one worker finishes
        if let Some(event) = self.event_rx.recv().await {
            self.handle_event(event);
        }

        Ok(ProgressStatus::InProgress {
            active: self.active_jobs,
            queued: self.queue.len(),
            completed: self.completed_count,
            failed: self.failed_jobs.len(),
        })
    }

    fn requests_left(&self) -> usize {
        self.queue.len() + self.active_jobs
    }

    fn len(&self) -> usize {
        self.queue.len() + self.completed_count + self.failed_jobs.len() + self.active_jobs
    }

    fn add_object(&mut self, obj: DownloadableObject) {
        let x = DownloadJob {
            id: self.completed_count + self.queue.len() + self.failed_jobs.len() + self.active_jobs,
            url: obj.url,
            dest: obj.path,
            expected_bytes: obj.hash,
        };
        self.queue.push_back(x);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use super::*;
    use crate::engine::DownloadableObject;
    use crate::test_support::TestResult;

    fn sample_obj(name: &str) -> DownloadableObject {
        DownloadableObject::new(
            &format!("https://example.com/{name}"),
            Path::new(&format!("/tmp/{name}")),
            Some(HashType::Sha1("deadbeef".into())),
        )
    }

    #[test]
    fn new_downloader_starts_empty() {
        let dl = Downloader::new();
        assert!(dl.is_empty());
        assert_eq!(dl.len(), 0);
        assert_eq!(dl.requests_left(), 0);
        assert_eq!(dl.active_jobs, 0);
        assert_eq!(dl.completed_count, 0);
        assert!(dl.failed_jobs.is_empty());
    }

    #[tokio::test]
    async fn empty_progress_returns_finished_immediately() -> TestResult<()> {
        let mut dl = Downloader::new();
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

    #[test]
    fn add_object_and_add_objects_update_queue_and_counts() {
        let mut dl = Downloader::new();
        dl.add_object(sample_obj("a.jar"));
        dl.add_objects([sample_obj("b.jar"), sample_obj("c.jar")]);

        assert!(!dl.is_empty());
        assert_eq!(dl.len(), 3);
        assert_eq!(dl.requests_left(), 3);

        let ids: HashSet<usize> = dl
            .queue
            .iter()
            .map(|j| j.id)
            .collect();
        assert_eq!(ids.len(), 3, "each queued job should have a unique id");
    }

    #[test]
    fn handle_event_updates_completed_and_failed_counts() {
        let mut dl = Downloader::new();
        dl.active_jobs = 2;

        dl.handle_event(WorkerEvent::Completed { id: 0 });
        assert_eq!(dl.active_jobs, 1);
        assert_eq!(dl.completed_count, 1);
        assert!(dl.failed_jobs.is_empty());

        dl.handle_event(WorkerEvent::Failed {
            id: 1,
            error: "404 not found".into(),
        });
        assert_eq!(dl.active_jobs, 0);
        assert_eq!(dl.completed_count, 1);
        assert_eq!(dl.failed_jobs, vec![(1, "404 not found".into())]);
    }

    #[test]
    fn handle_event_saturates_active_jobs_at_zero() {
        let mut dl = Downloader::new();
        dl.active_jobs = 0;

        dl.handle_event(WorkerEvent::Completed { id: 0 });
        assert_eq!(dl.active_jobs, 0);
        assert_eq!(dl.completed_count, 1);
    }

    #[test]
    fn len_and_requests_left_account_for_active_jobs() {
        let mut dl = Downloader::new();
        dl.add_objects([
            sample_obj("a.jar"),
            sample_obj("b.jar"),
            sample_obj("c.jar"),
        ]);

        // Simulate 2 jobs popped from the queue and currently in-flight.
        let _ = dl.queue.pop_front();
        let _ = dl.queue.pop_front();
        dl.active_jobs = 2;

        // Total jobs should stay 3 (1 queued + 2 active), and 3 jobs are still
        // unfinished.
        assert_eq!(dl.len(), 3, "len() should include active in-flight jobs");
        assert_eq!(
            dl.requests_left(),
            3,
            "requests_left() should include active in-flight jobs"
        );
    }

    #[test]
    fn add_object_assigns_unique_ids_while_jobs_are_active_or_failed() {
        let mut dl = Downloader::new();
        dl.add_objects([sample_obj("a.jar"), sample_obj("b.jar")]);
        let first = dl
            .queue
            .pop_front()
            .expect("first job");
        let second = dl
            .queue
            .pop_front()
            .expect("second job");
        dl.active_jobs = 1; // `first` is still in-flight
        dl.failed_jobs
            .push((second.id, "timeout".into())); // `second` failed

        dl.add_object(sample_obj("c.jar"));
        let third = dl
            .queue
            .pop_front()
            .expect("third job");

        assert_ne!(
            third.id, first.id,
            "new job id must not collide with active job id"
        );
        assert_ne!(
            third.id, second.id,
            "new job id must not collide with failed job id"
        );
    }

    #[tokio::test]
    async fn progress_drains_worker_events_and_finishes_with_failures() -> TestResult<()> {
        let mut dl = Downloader::new();
        dl.active_jobs = 2;
        dl.event_tx
            .send(WorkerEvent::Completed { id: 0 })?;
        dl.event_tx
            .send(WorkerEvent::Failed {
                id: 1,
                error: "boom".into(),
            })?;

        let status = dl.progress().await?;
        match status {
            ProgressStatus::Finished { completed, failed } => {
                assert_eq!(completed, 1);
                assert_eq!(failed, vec![(1, "boom".to_owned())]);
            }
            other => return Err(format!("expected Finished, got {other:?}").into()),
        }
        assert!(dl.failed_jobs.is_empty());
        Ok(())
    }
}
