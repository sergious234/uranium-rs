use std::path::PathBuf;

use log::{trace, warn};
use mine_data_structs::minecraft::Root;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::Result;
use crate::engine::{Downloader, FileDownloader, ProgressStatus};
use crate::error::UraniumError;
use crate::minecraft::client::install_client;
use crate::minecraft::libraries::prepare_libraries;
use crate::minecraft::runtime::RuntimeDownloader;
use crate::minecraft::steps::InstallCtx;
use crate::minecraft::{assets, version};

#[derive(Debug, Clone, PartialEq)]
pub enum InstallState {
    Initializing,
    Downloading { percent: f32, completed: usize },
    Libraries,
    InstallingRuntime,
    Completed,
    Failed(String),
}

/// The public handle returned to the library user.
pub struct Installer {
    rx: watch::Receiver<InstallState>,
    handle: JoinHandle<()>,
}

impl Installer {
    pub async fn new(target_dir: PathBuf, version: &str) -> Result<Self> {
        let requester = reqwest::Client::new();
        let minecraft_instance = version::fetch_root(&requester, version).await?;

        Ok(Self::run(target_dir, minecraft_instance))
    }

    /// Starts the installation FSM in the background and returns immediately.
    fn run(target_dir: PathBuf, version: Root) -> Self {
        let (tx, rx) = watch::channel(InstallState::Initializing);

        let handle = tokio::spawn(async move {
            Self::run_fsm(tx, target_dir, version).await;
        });

        Self { rx, handle }
    }

    /// Runs the installer until completion returning any error if happened or
    /// Ok(())
    pub async fn complete(mut self) -> Result<()> {
        loop {
            match self.next_state().await {
                Some(InstallState::Completed) => return Ok(()),
                Some(InstallState::Failed(e)) => return Err(UraniumError::other(e)),
                _ => {}
            }
        }
    }

    /// Returns the current state of the installation.
    pub fn progress(&self) -> InstallState {
        self.rx.borrow().clone()
    }

    /// Wait until an update from the fsm is received
    pub async fn next_state(&mut self) -> Option<InstallState> {
        self.rx.changed().await.ok()?;
        Some(self.rx.borrow().clone())
    }

    /// Aborts the background installation task.
    pub fn cancel(&self) {
        self.handle.abort();
    }

    async fn run_fsm(tx: watch::Sender<InstallState>, target_dir: PathBuf, version: Root) {
        // Helper to transition states; stops the FSM if the caller dropped the
        // handle.
        let transition = |state: InstallState| tx.send(state).is_ok();

        let mut ctx = InstallCtx {
            dot_minecraft_path: &target_dir,
            instance: &version,
            requester: &reqwest::Client::new(),
            downloader: &mut Downloader::new(),
        };

        // Step 1: Assets
        if !transition(InstallState::Downloading {
            percent: 0.0,
            completed: 0,
        }) {
            return;
        }
        if let Err(e) = Self::download_assets(&tx, &mut ctx).await {
            let _ = transition(InstallState::Failed(e.to_string()));
            return;
        }

        // Step 2: Libs
        trace!("Libs");
        if !transition(InstallState::Libraries {}) {
            return;
        }
        if let Err(e) = Self::download_libs(&tx, &mut ctx).await {
            let _ = transition(InstallState::Failed(e.to_string()));
            return;
        }

        // Step 3: Runtime
        trace!("Runtime");
        if !transition(InstallState::InstallingRuntime) {
            return;
        }
        if let Err(e) = Self::download_runtime(&tx, &mut ctx).await {
            let _ = transition(InstallState::Failed(e.to_string()));
            return;
        }

        // Terminal State
        let _ = transition(InstallState::Completed);
    }

    async fn download_assets(
        tx: &watch::Sender<InstallState>,
        ctx: &mut InstallCtx<'_, Downloader>,
    ) -> Result<()> {
        install_client(ctx).await?;

        let resources = assets::get_resources(ctx.requester, ctx.instance).await?;

        assets::create_indexes(
            ctx.dot_minecraft_path,
            &ctx.instance.get_index_name(),
            &resources,
        )
        .await?;
        assets::create_assets_folders(ctx.dot_minecraft_path, resources.objects.values())?;

        let objects = assets::get_assets_objects(ctx.dot_minecraft_path, resources);
        ctx.downloader
            .add_objects(objects);

        let downloader = &mut ctx.downloader;
        loop {
            match downloader.progress().await {
                Ok(ProgressStatus::InProgress {
                    completed, failed, ..
                }) => {
                    let p = (completed as f32 / downloader.len() as f32) * 100.0;

                    if failed > 0 {
                        warn!("There are failed jobs")
                    }
                    tx.send(InstallState::Downloading {
                        percent: p,
                        completed,
                    })
                    .map_err(|e| {
                        UraniumError::Other(format!(
                            "There was an error with tx while downloading assets {e}"
                        ))
                    })?;
                }
                Ok(ProgressStatus::Finished { .. }) => return Ok(()),
                Err(e) => {
                    tx.send(InstallState::Failed(e.to_string()))
                        .map_err(|e| {
                            UraniumError::Other(format!(
                                "There was an error with tx while downloading assets {e}"
                            ))
                        })?;
                    return Err(UraniumError::DownloadError);
                }
            }
        }
    }

    async fn download_libs(
        tx: &watch::Sender<InstallState>,
        ctx: &mut InstallCtx<'_, Downloader>,
    ) -> Result<()> {
        let minecraft_path = ctx.dot_minecraft_path;
        let libs = &ctx.instance.libraries;

        let objs = prepare_libraries(libs, minecraft_path)?;

        ctx.downloader
            .add_objects(objs);

        let downloader = &mut ctx.downloader;
        loop {
            match downloader.progress().await {
                Ok(ProgressStatus::InProgress { completed, .. }) => {
                    let percent = completed as f32 / downloader.len() as f32 * 100.0;
                    tx.send(InstallState::Downloading { percent, completed })
                        .map_err(|e| {
                            UraniumError::Other(format!(
                                "There was an error with tx while downloading assets {e}"
                            ))
                        })?;
                }
                Ok(ProgressStatus::Finished { .. }) => return Ok(()),
                Err(e) => {
                    tx.send(InstallState::Failed(e.to_string()))
                        .map_err(|e| {
                            UraniumError::Other(format!(
                                "There was an error with tx while downloading assets {e}"
                            ))
                        })?;
                    return Err(UraniumError::DownloadError);
                }
            }
        }
    }

    async fn download_runtime(
        _tx: &watch::Sender<InstallState>,
        ctx: &mut InstallCtx<'_, Downloader>,
    ) -> Result<()> {
        let runtime_res = RuntimeDownloader::<Downloader>::new(
            ctx.instance
                .java_version
                .component
                .to_string(),
        )
        .start()
        .await;

        runtime_res?;
        Ok(())
    }
}
