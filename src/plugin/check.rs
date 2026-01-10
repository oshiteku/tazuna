//! Plugin installation check.
//!
//! Checks if the jinba plugin is installed in Claude Code.

use std::path::PathBuf;

use crate::error::PluginError;

/// Name of the jinba plugin
pub const PLUGIN_NAME: &str = "jinba";

/// Get the path to Claude Code settings file
fn claude_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join("settings.json")
}

/// Check if the jinba plugin is installed in Claude Code.
///
/// Reads `~/.claude/settings.json` and checks for the plugin entry.
///
/// # Returns
///
/// - `Ok(true)` if plugin is installed
/// - `Ok(false)` if settings file doesn't exist or plugin not found
/// - `Err` if settings file exists but cannot be parsed
pub fn is_plugin_installed() -> Result<bool, PluginError> {
    let settings_path = claude_settings_path();

    // If settings file doesn't exist, plugin is not installed
    if !settings_path.exists() {
        return Ok(false);
    }

    let content =
        std::fs::read_to_string(&settings_path).map_err(PluginError::SettingsReadFailed)?;

    let settings: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| PluginError::SettingsParseFailed(e.to_string()))?;

    // Check plugins array for jinba
    let Some(plugins) = settings.get("plugins") else {
        return Ok(false);
    };

    let Some(plugins_array) = plugins.as_array() else {
        return Ok(false);
    };

    // Check if any plugin entry matches "jinba"
    let installed = plugins_array.iter().any(|p| {
        // Plugin can be a string (plugin name) or object with "name" field
        if let Some(name) = p.as_str() {
            return name == PLUGIN_NAME;
        }
        if let Some(obj) = p.as_object()
            && let Some(name) = obj.get("name").and_then(|n| n.as_str())
        {
            return name == PLUGIN_NAME;
        }
        false
    });

    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_name_constant() {
        assert_eq!(PLUGIN_NAME, "jinba");
    }

    #[test]
    fn claude_settings_path_contains_settings_json() {
        let path = claude_settings_path();
        assert!(path.ends_with("settings.json"));
        assert!(path.to_string_lossy().contains(".claude"));
    }
}
