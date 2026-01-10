//! jinba - TUI tool for managing multiple Claude Code sessions
//!
//! Provides PTY-based session management, git worktree integration,
//! and Claude Code hooks-based notifications.

pub mod cli;
pub mod config;
pub mod error;
pub mod hooks;
pub mod notification;
pub mod plugin;
pub mod session;
pub mod tui;
pub mod worktree;

pub use cli::{Cli, Commands};
pub use config::Config;
pub use error::{
    ConfigError, HooksError, NotificationError, PluginError, SessionError, WorktreeError,
};
pub use hooks::{HookEvent, HookEventType, HooksClient, HooksServer, default_socket_path};
pub use notification::{NotificationManager, NotificationStatus, TerminalBell, WebhookNotifier};
pub use plugin::{install_plugin, is_plugin_installed, plugin_path};
pub use session::{
    NativePty, OscParser, OscResult, PtyConfig, PtyHandle, Session, SessionCommand, SessionEvent,
    SessionId, SessionManager, SessionStatus,
};
pub use worktree::{NativeWorktreeManager, WorktreeInfo, WorktreeManager};
