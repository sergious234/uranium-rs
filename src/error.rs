use reqwest::header::InvalidHeaderValue;
use serde_json::Error as SerdeError;
use thiserror::Error;
use tokio::task::JoinError;

use crate::engine::DownloadableObject;

pub type Result<T> = std::result::Result<T, UraniumError>;

#[derive(Debug, Error)]
pub enum UraniumError {
    #[error("Wrong file format")]
    WrongFileFormat,
    #[error("Wrong modpack format")]
    WrongModpackFormat,
    #[error("File `{0}` not found")]
    FileNotFound(String),
    #[error("IO Error: `{context}` `{source}`")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("Error downloading files")]
    DownloadError,
    #[error("Error making the requests: `{0}`")]
    RequestError(reqwest::Error),
    #[error("File hash doesnt match")]
    FileNotMatch(DownloadableObject),
    #[error("Files hashes doesnt match")]
    FilesDontMatch(Box<[DownloadableObject]>),
    #[error("Zip Error: `{0}`")]
    ZipError(zip::result::ZipError),
    #[error("Can't compress the modpack")]
    CantCompress,
    #[error("Error in async task")]
    AsyncRuntimeError,
    #[error("Error: `{0}`")]
    Other(String),
    #[error("Serialization error: `{0}`")]
    SerdeError(SerdeError),
}

pub(crate) trait IoContext<T> {
    /// Wraps an I/O error with a lazily evaluated context message.
    ///
    /// The closure `f` is only called if the result is an `Err`, avoiding
    /// unnecessary string allocations on the success path.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use crate::error::{IoContext, UraniumError};
    ///
    /// async fn create_client(path: &Path) -> Result<(), UraniumError> {
    ///     tokio::fs::File::create(path)
    ///         .await
    ///         .io_context(|| format!("couldn't create client file {}", path.display()))?;
    ///     Ok(())
    /// }
    /// ```
    fn io_context<F, S>(self, f: F) -> Result<T>
    where
        F: FnOnce() -> S,
        S: Into<String>;
}


impl<T> IoContext<T> for std::io::Result<T> {
    fn io_context<F, S>(self, f: F) -> Result<T>
    where
        F: FnOnce() -> S,
        S: Into<String>,
    {
        self.map_err(|source| UraniumError::Io {
            context: f().into(),
            source,
        })
    }
}

impl UraniumError {
    pub fn other<T: ToString>(msg: T) -> Self {
        Self::Other(msg.to_string())
    }
}

impl From<reqwest::Error> for UraniumError {
    fn from(value: reqwest::Error) -> Self {
        UraniumError::RequestError(value)
    }
}

impl From<InvalidHeaderValue> for UraniumError {
    fn from(_value: InvalidHeaderValue) -> Self {
        UraniumError::Other("No context was added".into())
    }
}

impl From<std::io::Error> for UraniumError {
    fn from(value: std::io::Error) -> Self {
        UraniumError::Io {
            context: "No context was added".to_string(),
            source: value,
        }
    }
}

impl From<zip::result::ZipError> for UraniumError {
    fn from(value: zip::result::ZipError) -> Self {
        UraniumError::ZipError(value)
    }
}

impl From<SerdeError> for UraniumError {
    fn from(value: SerdeError) -> Self {
        UraniumError::SerdeError(value)
    }
}

impl From<JoinError> for UraniumError {
    // TODO!: Add more variants ?.? ?
    fn from(_value: JoinError) -> Self {
        Self::AsyncRuntimeError
    }
}
