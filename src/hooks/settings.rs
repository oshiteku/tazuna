//! Claude Code settings.json configuration.
//!
//! Auto-configures hooks in worktree/.claude/settings.json.

use std::path::Path;

use serde_json::{Value, json};

use crate::error::HooksError;
use crate::hooks::HookEventType;

/// Configure hooks in worktree/.claude/settings.json
///
/// Creates or updates the settings file with hooks for all event types.
/// Existing settings are preserved, only the hooks section is updated.
pub fn configure_hooks(worktree_path: &Path) -> Result<(), HooksError> {
    let settings_dir = worktree_path.join(".claude");
    std::fs::create_dir_all(&settings_dir).map_err(HooksError::ScriptGenFailed)?;

    let settings_path = settings_dir.join("settings.json");

    // Load existing settings or create empty object
    let mut settings = if settings_path.exists() {
        let content =
            std::fs::read_to_string(&settings_path).map_err(HooksError::ScriptGenFailed)?;
        serde_json::from_str(&content).unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };

    // Generate hooks configuration
    let hooks = generate_hooks_config();

    // Merge hooks into settings
    if let Value::Object(ref mut map) = settings {
        map.insert("hooks".to_string(), hooks);
    }

    // Write back
    let content = serde_json::to_string_pretty(&settings)
        .map_err(|e| HooksError::ScriptGenFailed(std::io::Error::other(e.to_string())))?;
    std::fs::write(&settings_path, content).map_err(HooksError::ScriptGenFailed)?;

    Ok(())
}

/// Generate hooks configuration for all event types
fn generate_hooks_config() -> Value {
    let mut hooks = serde_json::Map::new();

    for event_type in HookEventType::ALL {
        let hook_name = event_type.as_hook_name();
        let hook_config = json!([{
            "matcher": "",
            "hooks": [{
                "type": "command",
                "command": "jinba notify"
            }]
        }]);
        hooks.insert(hook_name.to_string(), hook_config);
    }

    Value::Object(hooks)
}

/// Remove hooks configuration from worktree
pub fn remove_hooks(worktree_path: &Path) -> Result<(), HooksError> {
    let settings_path = worktree_path.join(".claude").join("settings.json");

    if !settings_path.exists() {
        return Ok(());
    }

    let content = std::fs::read_to_string(&settings_path).map_err(HooksError::ScriptGenFailed)?;
    let mut settings: Value =
        serde_json::from_str(&content).map_err(|e| HooksError::ParseFailed(e.to_string()))?;

    // Remove hooks section
    if let Value::Object(ref mut map) = settings {
        map.remove("hooks");
    }

    // Write back (or remove if empty)
    if settings == json!({}) {
        std::fs::remove_file(&settings_path).map_err(HooksError::ScriptGenFailed)?;
    } else {
        let content = serde_json::to_string_pretty(&settings)
            .map_err(|e| HooksError::ScriptGenFailed(std::io::Error::other(e.to_string())))?;
        std::fs::write(&settings_path, content).map_err(HooksError::ScriptGenFailed)?;
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn configure_hooks_creates_directory_and_file() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        configure_hooks(worktree).expect("configure hooks");

        let settings_path = worktree.join(".claude").join("settings.json");
        assert!(settings_path.exists());
    }

    #[test]
    fn configure_hooks_contains_all_events() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        configure_hooks(worktree).expect("configure hooks");

        let settings_path = worktree.join(".claude").join("settings.json");
        let content = std::fs::read_to_string(settings_path).expect("read settings");
        let settings: Value = serde_json::from_str(&content).expect("parse settings");

        let hooks = settings.get("hooks").expect("hooks section");

        for event_type in HookEventType::ALL {
            let hook_name = event_type.as_hook_name();
            assert!(
                hooks.get(hook_name).is_some(),
                "missing hook for {hook_name}"
            );
        }
    }

    #[test]
    fn configure_hooks_uses_jinba_notify() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        configure_hooks(worktree).expect("configure hooks");

        let settings_path = worktree.join(".claude").join("settings.json");
        let content = std::fs::read_to_string(settings_path).expect("read settings");
        let settings: Value = serde_json::from_str(&content).expect("parse settings");

        let pre_tool = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .expect("command");
        assert_eq!(pre_tool, "jinba notify");
    }

    #[test]
    fn configure_hooks_preserves_existing_settings() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();
        let claude_dir = worktree.join(".claude");
        std::fs::create_dir_all(&claude_dir).expect("create .claude");

        // Create existing settings
        let existing = json!({
            "model": "opus",
            "customKey": "value"
        });
        std::fs::write(
            claude_dir.join("settings.json"),
            serde_json::to_string(&existing).expect("serialize"),
        )
        .expect("write");

        configure_hooks(worktree).expect("configure hooks");

        let content =
            std::fs::read_to_string(claude_dir.join("settings.json")).expect("read settings");
        let settings: Value = serde_json::from_str(&content).expect("parse settings");

        // Original settings preserved
        assert_eq!(settings["model"], "opus");
        assert_eq!(settings["customKey"], "value");

        // Hooks added
        assert!(settings["hooks"].is_object());
    }

    #[test]
    fn remove_hooks_removes_hooks_section() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        // First configure hooks
        configure_hooks(worktree).expect("configure hooks");

        // Add another setting
        let settings_path = worktree.join(".claude").join("settings.json");
        let content = std::fs::read_to_string(&settings_path).expect("read");
        let mut settings: Value = serde_json::from_str(&content).expect("parse");
        settings["model"] = json!("opus");
        std::fs::write(
            &settings_path,
            serde_json::to_string(&settings).expect("serialize"),
        )
        .expect("write");

        // Remove hooks
        remove_hooks(worktree).expect("remove hooks");

        // Check hooks removed but model preserved
        let content = std::fs::read_to_string(&settings_path).expect("read");
        let settings: Value = serde_json::from_str(&content).expect("parse");
        assert!(settings.get("hooks").is_none());
        assert_eq!(settings["model"], "opus");
    }

    #[test]
    fn remove_hooks_deletes_empty_file() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        // Configure hooks only
        configure_hooks(worktree).expect("configure hooks");

        // Remove hooks
        remove_hooks(worktree).expect("remove hooks");

        // File should be deleted
        let settings_path = worktree.join(".claude").join("settings.json");
        assert!(!settings_path.exists());
    }

    #[test]
    fn remove_hooks_nonexistent_file_ok() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let worktree = temp.path();

        // Should not error on nonexistent file
        remove_hooks(worktree).expect("remove hooks");
    }

    #[test]
    fn generate_hooks_config_has_correct_structure() {
        let hooks = generate_hooks_config();
        let obj = hooks.as_object().expect("hooks is object");

        assert_eq!(obj.len(), 10); // All 10 hook types

        for (name, config) in obj {
            assert!(
                HookEventType::ALL.iter().any(|t| t.as_hook_name() == name),
                "unexpected hook name: {name}"
            );

            let arr = config.as_array().expect("config is array");
            assert_eq!(arr.len(), 1);

            let entry = &arr[0];
            assert_eq!(entry["matcher"], "");
            assert_eq!(entry["hooks"][0]["type"], "command");
            assert_eq!(entry["hooks"][0]["command"], "jinba notify");
        }
    }
}
