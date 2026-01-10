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

/// Check if a plugin is installed based on settings JSON content.
///
/// This is the core logic extracted for testability.
fn check_plugin_in_settings(settings: &serde_json::Value, plugin_name: &str) -> bool {
    let Some(plugins) = settings.get("plugins") else {
        return false;
    };

    let Some(plugins_array) = plugins.as_array() else {
        return false;
    };

    plugins_array.iter().any(|p| {
        // Plugin can be a string (plugin name) or object with "name" field
        if let Some(name) = p.as_str() {
            return name == plugin_name;
        }
        if let Some(obj) = p.as_object()
            && let Some(name) = obj.get("name").and_then(|n| n.as_str())
        {
            return name == plugin_name;
        }
        false
    })
}

/// Check if a plugin is installed by reading a settings file.
///
/// This is the testable version that accepts a path.
fn is_plugin_installed_at(settings_path: &std::path::Path) -> Result<bool, PluginError> {
    // If settings file doesn't exist, plugin is not installed
    if !settings_path.exists() {
        return Ok(false);
    }

    let content =
        std::fs::read_to_string(settings_path).map_err(PluginError::SettingsReadFailed)?;

    let settings: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| PluginError::SettingsParseFailed(e.to_string()))?;

    Ok(check_plugin_in_settings(&settings, PLUGIN_NAME))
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
    is_plugin_installed_at(&claude_settings_path())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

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

    #[test]
    fn check_plugin_empty_settings() {
        let settings = json!({});
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_no_plugins_array() {
        let settings = json!({"other": "value"});
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_empty_plugins_array() {
        let settings = json!({"plugins": []});
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_string_format_found() {
        let settings = json!({"plugins": ["other", "jinba", "another"]});
        assert!(check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_string_format_not_found() {
        let settings = json!({"plugins": ["other", "another"]});
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_object_format_found() {
        let settings = json!({
            "plugins": [
                {"name": "other"},
                {"name": "jinba", "version": "1.0.0"},
                {"name": "another"}
            ]
        });
        assert!(check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_object_format_not_found() {
        let settings = json!({
            "plugins": [
                {"name": "other"},
                {"name": "another"}
            ]
        });
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_mixed_format() {
        let settings = json!({
            "plugins": [
                "string-plugin",
                {"name": "jinba"},
                "another-string"
            ]
        });
        assert!(check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_plugins_not_array() {
        let settings = json!({"plugins": "not-an-array"});
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn check_plugin_object_without_name() {
        let settings = json!({
            "plugins": [
                {"version": "1.0.0"},
                {"other": "field"}
            ]
        });
        assert!(!check_plugin_in_settings(&settings, "jinba"));
    }

    #[test]
    fn is_plugin_installed_at_nonexistent_file() {
        let temp_dir = TempDir::new().unwrap();
        let settings_path = temp_dir.path().join("nonexistent.json");
        let result = is_plugin_installed_at(&settings_path);
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn is_plugin_installed_at_empty_settings() {
        let temp_dir = TempDir::new().unwrap();
        let settings_path = temp_dir.path().join("settings.json");
        std::fs::write(&settings_path, "{}").unwrap();
        let result = is_plugin_installed_at(&settings_path);
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn is_plugin_installed_at_plugin_found() {
        let temp_dir = TempDir::new().unwrap();
        let settings_path = temp_dir.path().join("settings.json");
        let content = json!({"plugins": ["jinba"]}).to_string();
        std::fs::write(&settings_path, content).unwrap();
        let result = is_plugin_installed_at(&settings_path);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn is_plugin_installed_at_plugin_not_found() {
        let temp_dir = TempDir::new().unwrap();
        let settings_path = temp_dir.path().join("settings.json");
        let content = json!({"plugins": ["other"]}).to_string();
        std::fs::write(&settings_path, content).unwrap();
        let result = is_plugin_installed_at(&settings_path);
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn is_plugin_installed_at_invalid_json() {
        let temp_dir = TempDir::new().unwrap();
        let settings_path = temp_dir.path().join("settings.json");
        std::fs::write(&settings_path, "not valid json").unwrap();
        let result = is_plugin_installed_at(&settings_path);
        assert!(result.is_err());
        assert!(matches!(result, Err(PluginError::SettingsParseFailed(_))));
    }
}
