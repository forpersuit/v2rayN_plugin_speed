use std::path::{Path, PathBuf};

/// Normalize a user-supplied path: if they picked `guiConfigs` or `binConfigs`,
/// step up to the parent v2rayN root directory.
pub fn normalize_v2rayn_dir(path: &Path) -> PathBuf {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if name.eq_ignore_ascii_case("guiConfigs") || name.eq_ignore_ascii_case("binConfigs") {
            if let Some(parent) = path.parent() {
                return parent.to_path_buf();
            }
        }
    }
    path.to_path_buf()
}

/// Checks whether a directory looks like a valid v2rayN data/root directory.
pub fn is_valid_v2rayn_dir(path: &Path) -> bool {
    let root = normalize_v2rayn_dir(path);
    root.join("guiConfigs").join("guiNConfig.json").is_file()
        || root.join("guiConfigs").join("guiNDB.db").is_file()
        || root.join("binConfigs").join("config.json").is_file()
}

/// Discover the v2rayN data directory using explicit override, env var,
/// sibling portable directory, and platform-standard application data paths.
pub fn discover_v2rayn_dir(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = configured {
        let normalized = normalize_v2rayn_dir(path);
        if is_valid_v2rayn_dir(&normalized) {
            return Some(normalized);
        }
    }

    if let Ok(env_dir) = std::env::var("V2RAYN_DATA_DIR") {
        let candidate = normalize_v2rayn_dir(Path::new(&env_dir));
        if is_valid_v2rayn_dir(&candidate) {
            return Some(candidate);
        }
    }

    for candidate in platform_candidates() {
        let normalized = normalize_v2rayn_dir(&candidate);
        if is_valid_v2rayn_dir(&normalized) {
            return Some(normalized);
        }
    }

    None
}

fn platform_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    // Portable co-location: widget placed inside or beside a portable v2rayN folder.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                candidates.push(parent.to_path_buf());
                candidates.push(parent.join("v2rayN"));
            }
        }
    }

    if let Some(data_local) = dirs::data_local_dir() {
        candidates.push(data_local.join("v2rayN"));
    }
    if let Some(data_dir) = dirs::data_dir() {
        candidates.push(data_dir.join("v2rayN"));
    }
    if let Some(config_dir) = dirs::config_dir() {
        candidates.push(config_dir.join("v2rayN"));
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Desktop").join("v2rayN"));
            candidates.push(home.join("Downloads").join("v2rayN"));
            candidates.push(home.join("v2rayN"));
        }
        for fixed in [
            r"C:\v2rayN",
            r"D:\v2rayN",
            r"E:\v2rayN",
            r"C:\Program Files\v2rayN",
            r"D:\Program Files\v2rayN",
        ] {
            candidates.push(PathBuf::from(fixed));
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".local/share/v2rayN"));
            candidates.push(home.join(".config/v2rayN"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Library/Application Support/v2rayN"));
            candidates.push(home.join(".local/share/v2rayN"));
        }
    }

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn normalizes_gui_and_bin_subfolders_to_root() {
        let dir = tempdir().unwrap();
        let gui_dir = dir.path().join("guiConfigs");
        fs::create_dir_all(&gui_dir).unwrap();
        fs::write(gui_dir.join("guiNConfig.json"), "{}").unwrap();

        assert_eq!(normalize_v2rayn_dir(&gui_dir), dir.path());
        assert!(is_valid_v2rayn_dir(&gui_dir));
        assert_eq!(
            discover_v2rayn_dir(Some(&gui_dir)),
            Some(dir.path().to_path_buf())
        );
    }

    #[test]
    fn rejects_empty_directory_as_invalid() {
        let dir = tempdir().unwrap();
        assert!(!is_valid_v2rayn_dir(dir.path()));
    }
}
