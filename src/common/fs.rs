use std::{
    fs::{File, create_dir, remove_dir_all},
    path::Path,
};

use log::{error, warn};

use crate::{
    common::constants::TEMP_DIR,
    error::{IoContext, Result, UraniumError},
};

pub fn unzip_temp_pack<I: AsRef<Path>>(file_path: I) -> Result<()> {
    unzip_temp_pack_at(file_path.as_ref(), &TEMP_DIR)
}

pub fn remove_temp_pack() {
    if remove_dir_all(TEMP_DIR.as_path()).is_err() {
        error!("Error at deleting temp dir");
    }
}

/// Extracts `zip_path` into `tmp` directory (DI variant — injectable `tmp` for
/// tests). The global `unzip_temp_pack` delegates to this with `TEMP_DIR`.
pub fn unzip_temp_pack_at(zip_path: &Path, tmp: &Path) -> Result<()> {
    let zip_file =
        File::open(zip_path).io_context(|| format!("couldn't open the zip file {zip_path:?}"))?;
    let mut zip = zip::ZipArchive::new(zip_file).map_err(|_| UraniumError::WrongFileFormat)?;

    create_dir(tmp)
        .io_context(|| format!("Couldn't crate temp dir {tmp:?}"))
        .inspect_err(|e| warn!("{}", e))?;

    // if create_dir(tmp).is_err() {
    //     warn!("Could not create temporal dir");
    //     // try to clean stale tmp and signal retry
    //     if remove_dir_all(tmp).is_err() {
    //         error!("Error at deleting temp dir");
    //     }
    //     return Err(UraniumError::CantCreateDir("temp_dir"));
    // }

    if let Err(e) = zip.extract(tmp) {
        error!("Error while extracting the modpack");
        return Err(UraniumError::ZipError(e));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestResult, write_zip};

    #[test]
    fn unzip_temp_pack_at_extracts_valid_archive() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let zip_path = dir.path().join("pack.mrpack");
        let out_dir = dir.path().join("extracted");

        write_zip(
            &zip_path,
            &[
                ("modrinth.index.json", br#"{"name":"demo"}"#),
                ("overrides/config/app.cfg", b"enabled=true"),
            ],
        )?;

        unzip_temp_pack_at(&zip_path, &out_dir)?;

        assert_eq!(
            std::fs::read_to_string(out_dir.join("modrinth.index.json"))?,
            r#"{"name":"demo"}"#
        );
        assert_eq!(
            std::fs::read_to_string(out_dir.join("overrides/config/app.cfg"))?,
            "enabled=true"
        );
        Ok(())
    }

    #[test]
    fn unzip_temp_pack_at_rejects_invalid_zip() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let bad_zip = dir
            .path()
            .join("not-a-zip.mrpack");
        std::fs::write(&bad_zip, b"plain text, not a zip")?;
        let out_dir = dir.path().join("extracted");

        let err = unzip_temp_pack_at(&bad_zip, &out_dir).expect_err("should reject non-zip");
        assert!(matches!(err, UraniumError::WrongFileFormat));
        Ok(())
    }

    #[test]
    fn unzip_temp_pack_at_errors_on_missing_zip() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let missing = dir
            .path()
            .join("missing.mrpack");
        let out_dir = dir.path().join("extracted");

        let err = unzip_temp_pack_at(&missing, &out_dir).expect_err("should fail on missing file");
        assert!(matches!(err, UraniumError::Io { .. }));
        Ok(())
    }
}
