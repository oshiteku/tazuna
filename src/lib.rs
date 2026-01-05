//! jinba - TUI tool for managing multiple Claude Code sessions
//!
//! Provides PTY-based session management, git worktree integration,
//! and Claude Code hooks-based notifications.

pub mod config;
pub mod error;

pub use config::Config;
pub use error::{ConfigError, HooksError, NotificationError, SessionError, WorktreeError};
