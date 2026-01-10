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
mod tests {
    use super::*;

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
}
