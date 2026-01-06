//! jinba - TUI tool for managing multiple Claude Code sessions
//!
//! Provides PTY-based session management, git worktree integration,
//! and Claude Code hooks-based notifications.

pub mod config;
pub mod error;
pub mod session;
pub mod tui;
pub mod worktree;

pub use config::Config;
pub use error::{ConfigError, HooksError, NotificationError, SessionError, WorktreeError};
pub use session::{
    NativePty, OscParser, OscResult, PtyConfig, PtyHandle, Session, SessionCommand, SessionEvent,
    SessionId, SessionManager, SessionStatus,
};
pub use worktree::{NativeWorktreeManager, WorktreeInfo, WorktreeManager};
