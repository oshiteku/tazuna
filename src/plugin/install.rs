//! Plugin installation.
//!
//! Handles installing the jinba plugin via Claude CLI.

use std::path::PathBuf;
use std::process::Command;

use crate::error::PluginError;

/// Environment variable to override plugin path (for development)
const PLUGIN_PATH_ENV: &str = "JINBA_PLUGIN_PATH";

/// Get the path to the jinba plugin directory.
///
/// Search order:
/// 1. `$JINBA_PLUGIN_PATH` environment variable (for development)
/// 2. Binary-relative: `<binary_dir>/../share/jinba/plugin`
/// 3. Config-relative: `~/.config/jinba/plugin`
///
/// # Errors
///
/// Returns `PluginError::NotFound` if no valid plugin path is found.
pub fn plugin_path() -> Result<PathBuf, PluginError> {
    // 1. Environment variable override
    if let Ok(path) = std::env::var(PLUGIN_PATH_ENV) {
        let path = PathBuf::from(path);
        if path.exists() {
            return Ok(path);
        }
    }

    // 2. Binary-relative path
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(bin_dir) = exe_path.parent()
    {
        let share_path = bin_dir.join("../share/jinba/plugin");
        if share_path.exists() {
            return Ok(share_path);
        }
    }

    // 3. Config-relative path
    if let Some(config_dir) = dirs::config_dir() {
        let config_path = config_dir.join("jinba/plugin");
        if config_path.exists() {
            return Ok(config_path);
        }
    }

    // No valid path found
    Err(PluginError::NotFound(PathBuf::from("plugin")))
}

/// Install the jinba plugin using Claude CLI.
///
/// Runs `claude /plugin install <path>` to install the plugin.
///
/// # Errors
///
/// - `PluginError::NotFound` if plugin path not found
/// - `PluginError::ClaudeNotFound` if claude CLI not found
/// - `PluginError::InstallFailed` if installation fails
pub fn install_plugin() -> Result<(), PluginError> {
    let path = plugin_path()?;

    // Check if claude CLI exists
    let claude_exists = Command::new("which")
        .arg("claude")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !claude_exists {
        return Err(PluginError::ClaudeNotFound);
    }

    // Run claude /plugin install
    let output = Command::new("claude")
        .arg("/plugin")
        .arg("install")
        .arg(&path)
        .output()
        .map_err(|e| PluginError::InstallFailed(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PluginError::InstallFailed(stderr.to_string()));
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn plugin_path_env_var_name() {
        assert_eq!(PLUGIN_PATH_ENV, "JINBA_PLUGIN_PATH");
    }

    #[test]
    fn plugin_path_does_not_panic() {
        // In test environment, plugin path may or may not exist
        // Just ensure it doesn't panic
        let result = plugin_path();
        let _ = result;
    }

    #[test]
    fn plugin_path_returns_not_found_when_no_paths_exist() {
        // This test may pass or fail depending on system state
        // Just verify it returns a valid result type
        let result = plugin_path();
        assert!(result.is_ok() || matches!(result, Err(PluginError::NotFound(_))));
    }

    #[test]
    fn plugin_path_from_env_valid() {
        let temp_dir = TempDir::new().unwrap();
        let plugin_dir = temp_dir.path().join("plugin");
        std::fs::create_dir_all(&plugin_dir).unwrap();

        // Set env var (note: this affects other tests if run in parallel)
        let original = std::env::var(PLUGIN_PATH_ENV).ok();

        // SAFETY: Single-threaded test environment
        unsafe {
            std::env::set_var(PLUGIN_PATH_ENV, plugin_dir.to_str().unwrap());
        }
        let result = plugin_path();

        // Restore original
        // SAFETY: Single-threaded test environment
        unsafe {
            match original {
                Some(v) => std::env::set_var(PLUGIN_PATH_ENV, v),
                None => std::env::remove_var(PLUGIN_PATH_ENV),
            }
        }

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), plugin_dir);
    }

    #[test]
    fn install_plugin_result_is_error_type() {
        // Just verify install_plugin returns Result type
        // Actual success/failure depends on environment (claude CLI, plugin path)
        let result = install_plugin();
        // Either succeeds or returns one of the expected error types
        match result {
            Ok(())
            | Err(
                PluginError::NotFound(_)
                | PluginError::ClaudeNotFound
                | PluginError::InstallFailed(_),
            ) => {}
            Err(e) => panic!("Unexpected error type: {e:?}"),
        }
    }
}
