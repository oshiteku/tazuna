//! Application state types.
//!
//! State machine and snapshot types for TUI application.

use crate::session::{SessionId, SessionStatus};
use crate::tui::popup::LoadingOperation;

/// Application state machine
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AppState {
    /// Normal mode - terminal view with tab bar
    #[default]
    Normal,
    /// Workspace popup displayed (sessions + worktrees)
    WorkspacePopup,
    /// Confirm quit popup displayed
    ConfirmQuit,
    /// Error popup displayed
    ErrorPopup {
        /// Error message to display
        message: String,
        /// True if error occurred from workspace popup
        from_popup: bool,
    },
    /// Session terminated popup (Close/Keep choice)
    SessionTerminatedPopup {
        /// Terminated session ID
        session_id: SessionId,
        /// Exit code if available
        exit_code: Option<i32>,
    },
    /// Loading state for issue (fetching details + generating actions)
    IssueLoading {
        /// Issue number being loaded
        issue_number: u32,
        /// Current loading phase
        phase: LoadingOperation,
    },
    /// Action selection popup for issue
    ActionSelectPopup {
        /// Selected issue number
        issue_number: u32,
        /// Generated action choices
        choices: Vec<crate::github::ActionChoice>,
    },
    /// Confirm dangerous permissions popup
    ConfirmPermissions {
        /// Branch to be created
        branch: String,
        /// Prompt to be injected
        prompt: String,
        /// Whether "Yes" is selected
        selected_yes: bool,
    },
}

/// Session snapshot for display
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    /// Session ID
    pub id: SessionId,
    /// Session name
    pub name: String,
    /// Session status
    pub status: SessionStatus,
    /// Branch name (if associated with a worktree)
    pub branch: Option<String>,
}
