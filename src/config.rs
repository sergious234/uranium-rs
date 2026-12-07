use std::sync::RwLock;

/// Configuration for downloaders.
#[derive(Debug, Clone, Copy)]
pub struct DownloaderConfig {
    max_concurrent: usize,
}

impl Default for DownloaderConfig {
    /// Returns a DownloaderConfig with max_concurrent set to DEFAULT_NTHREADS.
    fn default() -> Self {
        Self {
            max_concurrent: DEFAULT_NTHREADS,
        }
    }
}

impl DownloaderConfig {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: max_concurrent.max(1),
        }
    }

    #[must_use]
    pub fn with_max_concurrent(mut self, max: usize) -> Self {
        self.max_concurrent = max.max(1);
        self
    }

    #[must_use]
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }
}

/// In case `NTHREADS` can't be read this value is returned.
pub const DEFAULT_NTHREADS: usize = 8;

/// Global concurrent limit — **deprecated**, prefer `DownloaderConfig`.
/// Kept so `crate::common::config::num_threads()` and `crate::set_threads`
/// continue to work without breaking existing callers.
pub static NTHREADS: RwLock<usize> = RwLock::new(DEFAULT_NTHREADS);

/// Returns the current global thread limit, falling back to `DEFAULT_NTHREADS`.
pub fn num_threads() -> usize {
    NTHREADS
        .read()
        .map(|g| *g)
        .unwrap_or(DEFAULT_NTHREADS)
}

/// Sets the global thread limit. Returns `None` if the lock is poisoned.
pub fn set_global_threads(t: usize) -> Option<()> {
    let mut g = NTHREADS.write().ok()?;
    *g = t.max(1);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloader_config_default_uses_default_nthreads() {
        let cfg = DownloaderConfig::default();
        assert_eq!(cfg.max_concurrent(), DEFAULT_NTHREADS);
    }

    #[test]
    fn downloader_config_with_max_concurrent_clamps_zero_to_one() {
        let cfg = DownloaderConfig::default().with_max_concurrent(0);
        assert_eq!(cfg.max_concurrent(), 1);
        assert_eq!(
            cfg.with_max_concurrent(16)
                .max_concurrent(),
            16
        );
    }

    #[test]
    fn downloader_config_new_clamps_zero_to_one() {
        // Passing 0 to a semaphore would deadlock downloads.
        let cfg = DownloaderConfig::new(0);
        assert!(
            cfg.max_concurrent() >= 1,
            "DownloaderConfig::new(0) should clamp to at least 1"
        );
    }
}
