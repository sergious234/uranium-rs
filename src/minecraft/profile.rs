use std::fs::File;
use std::path::Path;

use log::{error, info};
use mine_data_structs::minecraft::{Profile, ProfilesJson};

use crate::common::constants::PROFILES_FILE;
use crate::error::{IoContext, Result, UraniumError};

pub fn add_instance(
    minecraft_path: &Path,
    minecraft_id: &str,
    instance_name: &str,
    icon: Option<&str>,
) -> Result<()> {
    let profiles_path = minecraft_path
        .to_path_buf()
        .join(PROFILES_FILE);

    if !profiles_path.exists() {
        error!("{profiles_path:?} doesn't exist!");
        return Err(UraniumError::FileNotFound(
            profiles_path
                .display()
                .to_string(),
        ));
    }

    let mut profiles: ProfilesJson = match serde_json::from_reader(File::open(&profiles_path)?) {
        Ok(v) => v,
        Err(e) => Err(UraniumError::Other(e.to_string()))?,
    };

    let icon = icon.unwrap_or("Grass");
    let new_profile = Profile::new(
        icon,
        minecraft_id,
        instance_name,
        "custom",
        Some(minecraft_path),
    );
    profiles.insert(instance_name, new_profile);

    info!("Writing new profile");

    let Ok(content) = serde_json::to_string_pretty(&profiles) else {
        return Err(UraniumError::WrongFileFormat);
    };

    std::fs::write(&profiles_path, content)
        .io_context(|| format!("Couldn't write {profiles_path:?}"))
        .inspect_err(|e| error!("Error writing the new profile {e}"))?;

    info!("Profile added!");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestResult;

    fn seed_profiles_json(dir: &Path) -> TestResult<()> {
        let initial = serde_json::json!({
            "profiles": {},
            "settings": {
                "crashAssistance": true,
                "enableAdvanced": false,
                "enableAnalytics": false,
                "enableHistorical": false,
                "enableReleases": true,
                "enableSnapshots": false,
                "keepLauncherOpen": false,
                "profileSorting": "ByLastPlayed",
                "showGameLog": false,
                "showMenu": false,
                "soundOn": false
            },
            "version": 3
        });
        std::fs::write(dir.join(PROFILES_FILE), serde_json::to_string(&initial)?)?;
        Ok(())
    }

    #[test]
    fn add_instance_inserts_profile_into_existing_file() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        seed_profiles_json(dir.path())?;

        add_instance(dir.path(), "1.21.4", "MyPack", Some("Furnace"))?;

        let raw = std::fs::read_to_string(dir.path().join(PROFILES_FILE))?;
        let parsed: serde_json::Value = serde_json::from_str(&raw)?;
        let entry = &parsed["profiles"]["MyPack"];
        assert_eq!(entry["name"], "MyPack");
        assert_eq!(entry["lastVersionId"], "1.21.4");
        assert_eq!(entry["icon"], "Furnace");
        Ok(())
    }

    #[test]
    fn add_instance_defaults_icon_to_grass() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        seed_profiles_json(dir.path())?;

        add_instance(dir.path(), "1.21.4", "Vanilla", None)?;

        let raw = std::fs::read_to_string(dir.path().join(PROFILES_FILE))?;
        let parsed: serde_json::Value = serde_json::from_str(&raw)?;
        assert_eq!(parsed["profiles"]["Vanilla"]["icon"], "Grass");
        Ok(())
    }

    #[test]
    fn add_instance_errors_when_profiles_file_missing() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        let err = add_instance(dir.path(), "1.21.4", "Missing", None)
            .expect_err("should fail without launcher_profiles.json");
        assert!(matches!(err, UraniumError::FileNotFound(_)));
        Ok(())
    }

    #[test]
    fn add_instance_errors_on_malformed_profiles_json() -> TestResult<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(PROFILES_FILE), "not valid json")?;

        let err = add_instance(dir.path(), "1.21.4", "Broken", None)
            .expect_err("should fail on malformed JSON");
        assert!(matches!(err, UraniumError::Other(_)));
        Ok(())
    }
}
