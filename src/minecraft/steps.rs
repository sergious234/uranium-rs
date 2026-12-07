use std::path::Path;

use mine_data_structs::minecraft::Root;

use crate::engine::FileDownloader;

/// Context shared across installation steps.
/// Holds borrows to the facade's owned data to avoid cloning.
pub struct InstallCtx<'a, T: FileDownloader> {
    pub dot_minecraft_path: &'a Path,
    pub instance: &'a Root,
    pub requester: &'a reqwest::Client,
    pub downloader: &'a mut T,
}
