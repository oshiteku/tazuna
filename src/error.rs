//! Error types for jinba.
//!
//! Domain-specific errors using thiserror.

use std::path::PathBuf;
use thiserror::Error;

/// Session-related errors
#[derive(Debug, Error)]
pub enum SessionError {
    /// PTY creation failure
    #[error("failed to create PTY: {0}")]
    PtyCreation(#[source] std::io::Error),

    /// Session limit exceeded
    #[error("session limit reached (max: {max})")]
    LimitReached {
        /// Maximum allowed sessions
        max: usize,
    },

    /// Session not found
    #[error("session not found: {id}")]
    NotFound {
        /// Session ID that was not found
        id: String,
    },

    /// Process spawn failure
    #[error("failed to spawn process: {0}")]
    SpawnFailed(#[source] std::io::Error),
}

/// Configuration-related errors
#[derive(Debug, Error)]
pub enum ConfigError {
    /// File read failure
    #[error("failed to read config file at {path}: {source}")]
    ReadFailed {
        /// Path to the config file
        path: PathBuf,
        /// Underlying IO error
        #[source]
        source: std::io::Error,
    },

    /// Parse failure
    #[error("failed to parse config: {0}")]
    ParseFailed(#[source] toml::de::Error),

    /// Invalid value
    #[error("invalid config value: {field} - {message}")]
    InvalidValue {
        /// Field name with invalid value
        field: String,
        /// Description of why the value is invalid
        message: String,
    },
}

/// Worktree-related errors
#[derive(Debug, Error)]
pub enum WorktreeError {
    /// Git command failure
    #[error("git worktree command failed: {0}")]
    GitFailed(String),

    /// Path error
    #[error("invalid worktree path: {0}")]
    InvalidPath(PathBuf),
}

/// Hooks-related errors
#[derive(Debug, Error)]
pub enum HooksError {
    /// IPC failure
    #[error("IPC communication failed: {0}")]
    IpcFailed(#[source] std::io::Error),

    /// Script generation failure
    #[error("failed to generate hooks script: {0}")]
    ScriptGenFailed(#[source] std::io::Error),
}

/// Notification-related errors
#[derive(Debug, Error)]
pub enum NotificationError {
    /// OS notification failure
    #[error("OS notification failed: {0}")]
    OsFailed(String),

    /// Webhook failure
    #[error("webhook request failed: {0}")]
    WebhookFailed(#[source] reqwest::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_error_limit_reached_display() {
        let err = SessionError::LimitReached { max: 10 };
        assert_eq!(err.to_string(), "session limit reached (max: 10)");
    }

    #[test]
    fn session_error_not_found_display() {
        let err = SessionError::NotFound {
            id: "abc123".to_string(),
        };
        assert_eq!(err.to_string(), "session not found: abc123");
    }

    #[test]
    fn config_error_invalid_value_display() {
        let err = ConfigError::InvalidValue {
            field: "max_sessions".to_string(),
            message: "must be positive".to_string(),
        };
        assert!(err.to_string().contains("max_sessions"));
        assert!(err.to_string().contains("must be positive"));
    }

    #[test]
    fn worktree_error_git_failed_display() {
        let err = WorktreeError::GitFailed("branch already exists".to_string());
        assert!(err.to_string().contains("branch already exists"));
    }

    #[test]
    fn worktree_error_invalid_path_display() {
        let err = WorktreeError::InvalidPath(PathBuf::from("/invalid/path"));
        assert!(err.to_string().contains("/invalid/path"));
    }

    #[test]
    fn notification_error_os_failed_display() {
        let err = NotificationError::OsFailed("dbus error".to_string());
        assert!(err.to_string().contains("dbus error"));
    }
}
