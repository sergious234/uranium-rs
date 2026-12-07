//! Minecraft-specific download and verification.

mod assets;
mod client;
pub(crate) mod libraries;
mod profile;
mod steps;
pub mod verify;
mod version;
mod runtime;
pub mod installer;

pub(crate) use client::{get_index_path, get_lib_path};
// pub use installer_old::{MinecraftDownloadState, MinecraftDownloader};
pub use version::{get_last_release, get_last_snapshot, list_instances};
pub use installer::{Installer, InstallState};
