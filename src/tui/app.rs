//! TUI application state and event loop.
//!
//! Manages application state machine, handles input, and renders UI.

use std::collections::HashMap;
use std::io::Stdout;
use std::path::{Path, PathBuf};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout},
};
use tokio::sync::mpsc;

use crate::error::SessionError;
use crate::notification::TerminalBell;
use crate::session::{SessionCommand, SessionEvent, SessionId, SessionStatus};
use crate::tui::popup::{
    ActionSelectPopup, ActionSelectPopupState, ConfirmPermissionsPopup, ConfirmQuitPopup,
    ErrorPopup, IssueItem, PopupSection, SessionItem, SessionTerminatedPopup, WorkspacePopup,
    WorkspacePopupState, WorktreeItem, WorktreeLoadingState, centered_rect,
};
use crate::tui::status_bar::StatusBar;
use crate::tui::tabs::{StatusIndicator, TabBar, TabItem};
use crate::tui::terminal::TerminalView;

/// Approximate tab width for mouse click detection
const TAB_WIDTH: u16 = 15;

/// Previous state for returning after error popup
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviousState {
    /// Normal terminal view
    #[default]
    Normal,
    /// Workspace popup
    WorkspacePopup,
}

/// Phase of issue loading process
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IssueLoadingPhase {
    /// Fetching issue details from GitHub
    #[default]
    FetchingIssue,
    /// Generating action choices via claude -p
    GeneratingActions,
}

impl IssueLoadingPhase {
    /// Returns display message for this phase
    #[must_use]
    pub const fn message(&self) -> &'static str {
        match self {
            Self::FetchingIssue => "Fetching issue...",
            Self::GeneratingActions => "Generating actions...",
        }
    }
}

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
        /// State to return to after dismissing
        previous: PreviousState,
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
        phase: IssueLoadingPhase,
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

/// Actions that can be dispatched by input handling
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAction {
    // Note: CreateSession removed (Ctrl-t deprecated)
    // Session creation now via WorkspacePopup only
    /// Terminate current session
    TerminateCurrentSession,
    /// Switch to session by index
    SwitchSession(usize),
    /// Switch to next session
    NextSession,
    /// Switch to previous session
    PrevSession,
    /// Show workspace popup (sessions + worktrees)
    ShowWorkspacePopup,
    /// Hide current popup
    HidePopup,
    /// Show quit confirmation
    ShowConfirmQuit,
    /// Confirm quit application
    ConfirmQuit,
    /// Send input to current session
    SendInput(Vec<u8>),
    /// Scroll terminal view
    Scroll(i32),
    /// Resize terminal
    ResizeTerminal(u16, u16),
    /// Select next item in popup
    SelectNext,
    /// Select previous item in popup
    SelectPrev,
    /// Confirm selection in popup (switch to session)
    ConfirmSelection,
    /// Toggle quit selection
    ToggleQuitSelection,
    /// Quit application
    Quit,

    // New workspace popup actions
    /// Create session with branch name (input field → create worktree + session)
    CreateSessionWithBranch(String),
    /// Adopt existing worktree (start session in it)
    AdoptWorktree { path: PathBuf },
    /// Delete worktree without active session
    DeleteWorktree { path: PathBuf },
    /// Git pull on worktree
    PullWorktree { path: PathBuf },
    /// Input character for branch field
    InputChar(char),
    /// Delete char in input (backspace)
    InputBackspace,
    /// Move cursor left
    InputCursorLeft,
    /// Move cursor right
    InputCursorRight,
    /// Switch popup section (Tab)
    NextPopupSection,
    /// Switch popup section reverse (Shift-Tab)
    PrevPopupSection,
    /// Dismiss error popup
    DismissError,
    /// Cross-section navigation: next item (wraps `BranchInput` → `Sessions` → `Worktrees`)
    CrossSectionNext,
    /// Cross-section navigation: previous item (reverse wrap)
    CrossSectionPrev,
    /// Close terminated session (remove from list + cleanup worktree)
    CloseSession { id: SessionId },
    /// Select issue from issues section
    SelectIssue { number: u32 },
    /// Select action choice from action popup
    SelectActionChoice { index: usize },
    /// Toggle Yes/No in confirm permissions
    TogglePermissionsChoice,
    /// Confirm dangerous permissions (Y selected)
    ConfirmDangerousPermissions,
    /// Cancel and return to normal
    CancelIssueFlow,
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

/// TUI application
#[allow(clippy::struct_excessive_bools)]
pub struct TuiApp {
    /// Application state
    state: AppState,
    /// Session snapshots
    sessions: Vec<SessionSnapshot>,
    /// Active session index
    active_idx: usize,
    /// Terminal buffers (vt100 parsers)
    terminal_buffers: HashMap<SessionId, vt100::Parser>,
    /// Command sender
    cmd_tx: mpsc::Sender<SessionCommand>,
    /// Terminal size (rows, cols)
    size: (u16, u16),
    /// Maximum sessions
    max_sessions: usize,
    /// Workspace popup state (combined sessions + worktrees + issues)
    popup_state: WorkspacePopupState,
    /// Cached worktree list (refreshed on popup open)
    worktrees: Vec<WorktreeItem>,
    /// Cached GitHub issues list
    issues: Vec<IssueItem>,
    /// Confirm quit popup state
    quit_selected_yes: bool,
    /// Notification count (placeholder for hooks integration)
    notifications: usize,
    /// Terminal bell enabled
    terminal_bell: bool,
    /// Default arguments for Claude Code
    default_args: Vec<String>,
    /// Scroll offset per session
    scroll_offsets: HashMap<SessionId, usize>,
    /// Should quit flag
    should_quit: bool,
    /// Pending auto-input for newly created session
    pending_auto_input: Option<(SessionId, Vec<crate::session::AutoInputStep>)>,
    /// Whether "Claude Code" has been detected in session output (ready for input)
    auto_input_ready: bool,
    /// When to send next auto-input step
    auto_input_next_at: Option<std::time::Instant>,
    /// Action select popup state
    action_select_state: ActionSelectPopupState,
    /// Throbber state for `IssueLoading` popup
    issue_loading_throbber: throbber_widgets_tui::ThrobberState,
}

impl TuiApp {
    /// Create new TUI application
    #[must_use]
    pub fn new(
        cmd_tx: mpsc::Sender<SessionCommand>,
        max_sessions: usize,
        terminal_bell: bool,
        default_args: Vec<String>,
    ) -> Self {
        Self {
            state: AppState::Normal,
            sessions: Vec::new(),
            active_idx: 0,
            terminal_buffers: HashMap::new(),
            cmd_tx,
            size: (24, 80),
            max_sessions,
            popup_state: WorkspacePopupState::new(),
            worktrees: Vec::new(),
            issues: Vec::new(),
            quit_selected_yes: false,
            notifications: 0,
            terminal_bell,
            default_args,
            scroll_offsets: HashMap::new(),
            should_quit: false,
            pending_auto_input: None,
            auto_input_ready: false,
            auto_input_next_at: None,
            action_select_state: ActionSelectPopupState::new(),
            issue_loading_throbber: throbber_widgets_tui::ThrobberState::default(),
        }
    }

    /// Get current application state
    #[must_use]
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Get session count
    #[must_use]
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Check if should quit
    #[must_use]
    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    /// Get default Claude Code arguments
    #[must_use]
    pub fn default_args(&self) -> &[String] {
        &self.default_args
    }

    /// Set terminal size (sync version for initial setup)
    pub fn set_size(&mut self, rows: u16, cols: u16) {
        self.size = (rows, cols);
        // Resize all terminal buffers
        for parser in self.terminal_buffers.values_mut() {
            parser.set_size(rows, cols);
        }
    }

    /// Resize terminal and forward to PTY processes
    async fn resize_terminal(&mut self, rows: u16, cols: u16) {
        self.size = (rows, cols);
        // Resize vt100 parsers
        for parser in self.terminal_buffers.values_mut() {
            parser.set_size(rows, cols);
        }
        // Forward resize to PTY processes
        for session in &self.sessions {
            let _ = self
                .cmd_tx
                .send(SessionCommand::Resize {
                    id: session.id,
                    rows,
                    cols,
                })
                .await;
        }
    }

    /// Handle crossterm event
    pub fn handle_event(&mut self, event: &Event) -> Option<AppAction> {
        match event {
            Event::Key(key) => self.handle_key(*key),
            Event::Mouse(mouse) => self.handle_mouse(*mouse),
            Event::Resize(cols, rows) => Some(AppAction::ResizeTerminal(*rows, *cols)),
            _ => None,
        }
    }

    /// Handle key event
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<AppAction> {
        match self.state {
            AppState::Normal => self.handle_key_normal(key),
            AppState::WorkspacePopup => self.handle_key_workspace_popup(key),
            AppState::ConfirmQuit => self.handle_key_confirm_quit(key),
            AppState::ErrorPopup { .. } => self.handle_key_error_popup(key),
            AppState::SessionTerminatedPopup { session_id, .. } => {
                self.handle_key_session_terminated_popup(key, session_id)
            }
            AppState::IssueLoading { .. } => {
                // During loading, only Esc/Ctrl-g cancels
                self.handle_key_issue_loading(key)
            }
            AppState::ActionSelectPopup { .. } => self.handle_key_action_select_popup(key),
            AppState::ConfirmPermissions { .. } => self.handle_key_confirm_permissions(key),
        }
    }

    /// Handle key event in issue loading state
    #[allow(clippy::unused_self)]
    fn handle_key_issue_loading(&self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Esc => Some(AppAction::CancelIssueFlow),
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::CancelIssueFlow)
            }
            _ => None,
        }
    }

    /// Handle key event in action select popup
    fn handle_key_action_select_popup(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Esc => Some(AppAction::CancelIssueFlow),
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::CancelIssueFlow)
            }
            KeyCode::Up | KeyCode::Char('k') => Some(AppAction::SelectPrev),
            KeyCode::Down | KeyCode::Char('j') => Some(AppAction::SelectNext),
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::SelectPrev)
            }
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::SelectNext)
            }
            KeyCode::Enter => {
                if let AppState::ActionSelectPopup { ref choices, .. } = self.state
                    && let Some(idx) = self.action_select_state.selected()
                    && idx < choices.len()
                {
                    return Some(AppAction::SelectActionChoice { index: idx });
                }
                None
            }
            KeyCode::Char('m') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let AppState::ActionSelectPopup { ref choices, .. } = self.state
                    && let Some(idx) = self.action_select_state.selected()
                    && idx < choices.len()
                {
                    return Some(AppAction::SelectActionChoice { index: idx });
                }
                None
            }
            _ => None,
        }
    }

    /// Handle key event in confirm permissions popup
    fn handle_key_confirm_permissions(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::CancelIssueFlow)
            }
            KeyCode::Char('y' | 'Y') => Some(AppAction::ConfirmDangerousPermissions),
            KeyCode::Esc | KeyCode::Char('n' | 'N') => Some(AppAction::CancelIssueFlow),
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                Some(AppAction::TogglePermissionsChoice)
            }
            KeyCode::Enter | KeyCode::Char('m')
                if key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                if let AppState::ConfirmPermissions { selected_yes, .. } = self.state
                    && selected_yes
                {
                    return Some(AppAction::ConfirmDangerousPermissions);
                }
                Some(AppAction::CancelIssueFlow)
            }
            _ => None,
        }
    }

    /// Handle key event in session terminated popup
    fn handle_key_session_terminated_popup(
        &mut self,
        key: KeyEvent,
        session_id: SessionId,
    ) -> Option<AppAction> {
        match key.code {
            KeyCode::Char('c' | 'C') => {
                self.state = AppState::Normal;
                Some(AppAction::CloseSession { id: session_id })
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.state = AppState::Normal;
                None
            }
            _ => None,
        }
    }

    /// Handle key event in error popup
    #[allow(clippy::unused_self)]
    fn handle_key_error_popup(&self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Enter | KeyCode::Esc => Some(AppAction::DismissError),
            _ => None,
        }
    }

    #[allow(clippy::unused_self)]
    fn handle_key_normal(&mut self, key: KeyEvent) -> Option<AppAction> {
        // Check for Ctrl modifiers first
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                // Note: Ctrl-t removed (session creation via WorkspacePopup only)
                KeyCode::Char('w') => Some(AppAction::TerminateCurrentSession),
                KeyCode::Char('n') => Some(AppAction::NextSession),
                KeyCode::Char('p') => Some(AppAction::PrevSession),
                KeyCode::Char('s') => Some(AppAction::ShowWorkspacePopup),
                KeyCode::Char('q') => Some(AppAction::ShowConfirmQuit),
                _ => {
                    // Forward other Ctrl combinations to session
                    if let KeyCode::Char(c) = key.code {
                        // Ctrl+char sends ASCII 1-26 (Ctrl+a=1, Ctrl+b=2, etc.)
                        let ctrl_code = c.to_ascii_lowercase() as u8 - b'a' + 1;
                        Some(AppAction::SendInput(vec![ctrl_code]))
                    } else {
                        None
                    }
                }
            };
        }

        // Forward other keys to session
        match key.code {
            KeyCode::Char(c) => Some(AppAction::SendInput(c.to_string().into_bytes())),
            KeyCode::Enter => Some(AppAction::SendInput(vec![b'\r'])),
            KeyCode::Backspace => Some(AppAction::SendInput(vec![0x7f])),
            KeyCode::Tab => Some(AppAction::SendInput(vec![b'\t'])),
            KeyCode::BackTab => Some(AppAction::SendInput(b"\x1b[Z".to_vec())),
            KeyCode::Esc => Some(AppAction::SendInput(vec![0x1b])),
            KeyCode::Up => Some(AppAction::SendInput(b"\x1b[A".to_vec())),
            KeyCode::Down => Some(AppAction::SendInput(b"\x1b[B".to_vec())),
            KeyCode::Right => Some(AppAction::SendInput(b"\x1b[C".to_vec())),
            KeyCode::Left => Some(AppAction::SendInput(b"\x1b[D".to_vec())),
            KeyCode::Home => Some(AppAction::SendInput(b"\x1b[H".to_vec())),
            KeyCode::End => Some(AppAction::SendInput(b"\x1b[F".to_vec())),
            KeyCode::PageUp => Some(AppAction::Scroll(-10)),
            KeyCode::PageDown => Some(AppAction::Scroll(10)),
            KeyCode::Delete => Some(AppAction::SendInput(b"\x1b[3~".to_vec())),
            _ => None,
        }
    }

    /// Handle key event in workspace popup
    ///
    /// Behavior depends on current popup section (`BranchInput`, `Sessions`, `Worktrees`)
    fn handle_key_workspace_popup(&mut self, key: KeyEvent) -> Option<AppAction> {
        // Global popup keys
        match key.code {
            KeyCode::Esc => return Some(AppAction::HidePopup),
            KeyCode::Tab => return Some(AppAction::NextPopupSection),
            KeyCode::BackTab => return Some(AppAction::PrevPopupSection),
            _ => {}
        }

        // Emacs-style navigation (Ctrl-g/n/p/m)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('g') => return Some(AppAction::HidePopup),
                KeyCode::Char('n') => return Some(AppAction::CrossSectionNext),
                KeyCode::Char('p') => return Some(AppAction::CrossSectionPrev),
                KeyCode::Char('m') => return self.handle_enter_for_section(),
                KeyCode::Char('q') => return Some(AppAction::ShowConfirmQuit),
                _ => {}
            }
        }

        // Section-specific keys
        match self.popup_state.section {
            PopupSection::BranchInput => self.handle_key_branch_input(key),
            PopupSection::Sessions => self.handle_key_session_section(key),
            PopupSection::Worktrees => self.handle_key_worktree_section(key),
            PopupSection::Issues => self.handle_key_issue_section(key),
        }
    }

    /// Handle key event in issues section
    fn handle_key_issue_section(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Up => Some(AppAction::SelectPrev),
            KeyCode::Down => Some(AppAction::SelectNext),
            KeyCode::Enter => self
                .selected_issue()
                .map(|i| AppAction::SelectIssue { number: i.number }),
            _ => None,
        }
    }

    /// Handle key event in branch input section
    fn handle_key_branch_input(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Char(c) => Some(AppAction::InputChar(c)),
            KeyCode::Backspace => Some(AppAction::InputBackspace),
            KeyCode::Left => Some(AppAction::InputCursorLeft),
            KeyCode::Right => Some(AppAction::InputCursorRight),
            KeyCode::Enter if !self.popup_state.input.is_empty() => Some(
                AppAction::CreateSessionWithBranch(self.popup_state.input.clone()),
            ),
            _ => None,
        }
    }

    /// Handle key event in sessions section
    #[allow(clippy::unused_self)]
    fn handle_key_session_section(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Down => Some(AppAction::SelectNext),
            KeyCode::Up => Some(AppAction::SelectPrev),
            KeyCode::Enter => Some(AppAction::ConfirmSelection),
            KeyCode::Char('d') => self.selected_session_for_close(),
            _ => None,
        }
    }

    /// Get selected session for close action (only terminated sessions)
    fn selected_session_for_close(&self) -> Option<AppAction> {
        let idx = self.popup_state.session_list.selected()?;
        let session = self.sessions.get(idx)?;
        // Only allow close for terminated sessions
        if matches!(session.status, SessionStatus::Terminated { .. }) {
            Some(AppAction::CloseSession { id: session.id })
        } else {
            None
        }
    }

    /// Handle key event in worktrees section
    fn handle_key_worktree_section(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Down => Some(AppAction::SelectNext),
            KeyCode::Up => Some(AppAction::SelectPrev),
            KeyCode::Enter => self.selected_worktree().map(|w| AppAction::AdoptWorktree {
                path: w.path.clone(),
            }),
            KeyCode::Char('d') => self.selected_worktree().map(|w| AppAction::DeleteWorktree {
                path: w.path.clone(),
            }),
            KeyCode::Char('p') => self.selected_worktree().map(|w| AppAction::PullWorktree {
                path: w.path.clone(),
            }),
            _ => None,
        }
    }

    /// Get selected worktree item (if any)
    fn selected_worktree(&self) -> Option<&WorktreeItem> {
        self.popup_state
            .worktree_list
            .selected()
            .and_then(|idx| self.worktrees.get(idx))
    }

    /// Get selected issue item (if any)
    fn selected_issue(&self) -> Option<&IssueItem> {
        self.popup_state
            .issue_list
            .selected()
            .and_then(|idx| self.issues.get(idx))
    }

    /// Handle Enter for current popup section (Ctrl-m dispatch)
    fn handle_enter_for_section(&self) -> Option<AppAction> {
        match self.popup_state.section {
            PopupSection::BranchInput => {
                if self.popup_state.input.is_empty() {
                    None
                } else {
                    Some(AppAction::CreateSessionWithBranch(
                        self.popup_state.input.clone(),
                    ))
                }
            }
            PopupSection::Sessions => Some(AppAction::ConfirmSelection),
            PopupSection::Worktrees => self.selected_worktree().map(|w| AppAction::AdoptWorktree {
                path: w.path.clone(),
            }),
            PopupSection::Issues => self
                .selected_issue()
                .map(|i| AppAction::SelectIssue { number: i.number }),
        }
    }

    #[allow(clippy::unused_self)]
    fn handle_key_confirm_quit(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('n' | 'N') => Some(AppAction::HidePopup),
            KeyCode::Char('y' | 'Y') => Some(AppAction::ConfirmQuit),
            KeyCode::Tab | KeyCode::Left | KeyCode::Right => Some(AppAction::ToggleQuitSelection),
            _ => None,
        }
    }

    /// Handle mouse event
    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<AppAction> {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                // Check if click is on tab bar (first row)
                if mouse.row == 0 && self.state == AppState::Normal {
                    // Calculate which tab was clicked (simplified)
                    let idx = (mouse.column / TAB_WIDTH) as usize;
                    if idx < self.sessions.len() {
                        return Some(AppAction::SwitchSession(idx));
                    }
                }
                None
            }
            MouseEventKind::ScrollUp => Some(AppAction::Scroll(-3)),
            MouseEventKind::ScrollDown => Some(AppAction::Scroll(3)),
            _ => None,
        }
    }

    /// Dispatch action
    #[allow(clippy::too_many_lines)]
    pub async fn dispatch(&mut self, action: AppAction) -> Result<(), SessionError> {
        match action {
            AppAction::TerminateCurrentSession => {
                if let Err(e) = self.terminate_current_session().await {
                    self.show_error(e.to_string());
                }
            }
            AppAction::SwitchSession(idx) => {
                self.switch_session(idx);
            }
            AppAction::NextSession => {
                self.next_session();
            }
            AppAction::PrevSession => {
                self.prev_session();
            }
            AppAction::ShowWorkspacePopup => {
                self.state = AppState::WorkspacePopup;
                // Reset popup state and initialize selections
                self.popup_state = WorkspacePopupState::new();
                self.popup_state.session_list.select(Some(self.active_idx));
                // Sync list for instant display
                self.refresh_worktrees().await;
                if !self.worktrees.is_empty() {
                    self.popup_state.worktree_list.select(Some(0));
                }
                // Async fetch + status update (background)
                self.popup_state.loading = WorktreeLoadingState::Fetching;
                let _ = self
                    .cmd_tx
                    .send(SessionCommand::RefreshWorktreesAsync)
                    .await;
                // Fetch GitHub issues asynchronously
                let _ = self.cmd_tx.send(SessionCommand::FetchIssuesAsync).await;
            }
            AppAction::HidePopup => {
                self.state = AppState::Normal;
                self.popup_state.clear_input();
            }
            AppAction::ShowConfirmQuit => {
                self.state = AppState::ConfirmQuit;
                self.quit_selected_yes = false;
            }
            AppAction::ConfirmQuit | AppAction::Quit => {
                self.should_quit = true;
            }
            AppAction::SendInput(data) => {
                self.send_input(&data).await;
            }
            AppAction::Scroll(delta) => {
                self.scroll(delta);
            }
            AppAction::ResizeTerminal(rows, cols) => {
                self.resize_terminal(rows, cols).await;
            }
            AppAction::SelectNext => {
                self.select_next();
            }
            AppAction::SelectPrev => {
                self.select_prev();
            }
            AppAction::ConfirmSelection => {
                // Session selection in workspace popup
                if let Some(idx) = self.popup_state.session_list.selected() {
                    self.switch_session(idx);
                    self.state = AppState::Normal;
                    self.popup_state.clear_input();
                }
            }
            AppAction::ToggleQuitSelection => {
                self.quit_selected_yes = !self.quit_selected_yes;
            }

            // New workspace popup actions
            AppAction::CreateSessionWithBranch(branch) => {
                match self.create_session_with_branch(Some(branch)).await {
                    Ok(()) => {
                        self.popup_state.clear_input();
                        self.state = AppState::Normal;
                    }
                    Err(e) => self.show_error(e.to_string()),
                }
            }
            AppAction::AdoptWorktree { path } => match self.adopt_worktree(&path).await {
                Ok(()) => self.state = AppState::Normal,
                Err(e) => self.show_error(e.to_string()),
            },
            AppAction::DeleteWorktree { path } => {
                self.popup_state.loading = WorktreeLoadingState::Deleting { path: path.clone() };
                let _ = self
                    .cmd_tx
                    .send(SessionCommand::DeleteWorktreeAsync { path })
                    .await;
            }
            AppAction::PullWorktree { path } => {
                self.popup_state.loading = WorktreeLoadingState::Pulling { path: path.clone() };
                let _ = self
                    .cmd_tx
                    .send(SessionCommand::PullWorktreeAsync { path })
                    .await;
            }
            AppAction::InputChar(c) => {
                self.popup_state.input_char(c);
            }
            AppAction::InputBackspace => {
                self.popup_state.input_backspace();
            }
            AppAction::InputCursorLeft => {
                self.popup_state.cursor_left();
            }
            AppAction::InputCursorRight => {
                self.popup_state.cursor_right();
            }
            AppAction::NextPopupSection => {
                self.popup_state.next_section();
            }
            AppAction::PrevPopupSection => {
                self.popup_state.prev_section();
            }
            AppAction::DismissError => {
                if let AppState::ErrorPopup { previous, .. } = self.state {
                    self.state = match previous {
                        PreviousState::Normal => AppState::Normal,
                        PreviousState::WorkspacePopup => AppState::WorkspacePopup,
                    };
                }
            }
            AppAction::CrossSectionNext => {
                self.cross_section_next();
            }
            AppAction::CrossSectionPrev => {
                self.cross_section_prev();
            }
            AppAction::CloseSession { id } => {
                self.close_session(id).await;
            }
            AppAction::SelectIssue { number } => {
                // Transition to IssueLoading state and spawn async task
                self.state = AppState::IssueLoading {
                    issue_number: number,
                    phase: IssueLoadingPhase::FetchingIssue,
                };
                let _ = self
                    .cmd_tx
                    .send(SessionCommand::GenerateIssueActions {
                        issue_number: number,
                    })
                    .await;
            }
            AppAction::SelectActionChoice { index } => {
                // Get the choice and transition to ConfirmPermissions
                if let AppState::ActionSelectPopup { ref choices, .. } = self.state
                    && let Some(choice) = choices.get(index)
                {
                    self.state = AppState::ConfirmPermissions {
                        branch: choice.branch.clone(),
                        prompt: choice.prompt.clone(),
                        selected_yes: false,
                    };
                }
            }
            AppAction::TogglePermissionsChoice => {
                if let AppState::ConfirmPermissions {
                    ref mut selected_yes,
                    ..
                } = self.state
                {
                    *selected_yes = !*selected_yes;
                }
            }
            AppAction::ConfirmDangerousPermissions => {
                if let AppState::ConfirmPermissions {
                    ref branch,
                    ref prompt,
                    ..
                } = self.state
                {
                    let branch = branch.clone();
                    let prompt = prompt.clone();

                    // Create session with auto-input for /plan + prompt
                    // Split text and Enter to avoid Claude Code interpreting \r as newline
                    let auto_input = vec![
                        crate::session::AutoInputStep {
                            data: b"/plan".to_vec(),
                            delay_ms: 0, // Send immediately after ready
                        },
                        crate::session::AutoInputStep {
                            data: b"\r".to_vec(),
                            delay_ms: 50, // Enter after 50ms
                        },
                        crate::session::AutoInputStep {
                            data: prompt.into_bytes(),
                            delay_ms: 500, // Wait for /plan to complete
                        },
                        crate::session::AutoInputStep {
                            data: b"\r".to_vec(),
                            delay_ms: 50, // Enter after 50ms
                        },
                    ];

                    let (response_tx, response_rx) = tokio::sync::oneshot::channel();
                    let _ = self
                        .cmd_tx
                        .send(SessionCommand::CreateWithAutoInput {
                            cmd: "claude".to_string(),
                            args: vec!["--dangerously-skip-permissions".to_string()],
                            cwd: None,
                            branch_name: Some(branch),
                            rows: self.size.0,
                            cols: self.size.1,
                            auto_input,
                            response_tx,
                        })
                        .await;

                    match response_rx.await {
                        Ok(Ok(_id)) => {
                            self.state = AppState::Normal;
                        }
                        Ok(Err(e)) => {
                            self.show_error(e.to_string());
                        }
                        Err(_) => {
                            self.show_error("Session creation cancelled".to_string());
                        }
                    }
                }
            }
            AppAction::CancelIssueFlow => {
                self.state = AppState::Normal;
                self.action_select_state = ActionSelectPopupState::new();
            }
        }
        Ok(())
    }

    /// Transition to error popup state
    fn show_error(&mut self, message: String) {
        let previous = match self.state {
            AppState::WorkspacePopup => PreviousState::WorkspacePopup,
            _ => PreviousState::Normal,
        };
        self.state = AppState::ErrorPopup { message, previous };
    }

    /// Create session with optional branch name
    ///
    /// If branch is Some, creates worktree with that branch and starts session.
    /// If branch is None, auto-generates branch from session ID.
    async fn create_session_with_branch(
        &mut self,
        branch: Option<String>,
    ) -> Result<(), SessionError> {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();
        self.cmd_tx
            .send(SessionCommand::Create {
                cmd: "claude".to_string(),
                args: self.default_args.clone(),
                cwd: None,
                branch_name: branch,
                rows: self.size.0,
                cols: self.size.1,
                response_tx,
            })
            .await
            .map_err(|_| {
                SessionError::SpawnFailed(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "Failed to send create command",
                ))
            })?;

        // Wait for response
        if let Ok(result) = response_rx.await {
            result?;
        }
        Ok(())
    }

    /// Adopt existing worktree (start session in it)
    async fn adopt_worktree(&mut self, path: &Path) -> Result<(), SessionError> {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();
        self.cmd_tx
            .send(SessionCommand::CreateFromWorktree {
                worktree_path: path.to_path_buf(),
                cmd: "claude".to_string(),
                args: self.default_args.clone(),
                rows: self.size.0,
                cols: self.size.1,
                response_tx,
            })
            .await
            .map_err(|_| {
                SessionError::SpawnFailed(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "Failed to send adopt command",
                ))
            })?;

        if let Ok(result) = response_rx.await {
            result?;
        }
        Ok(())
    }

    /// Close terminated session (remove from list + cleanup worktree)
    async fn close_session(&mut self, id: SessionId) {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();
        if self
            .cmd_tx
            .send(SessionCommand::CloseSession { id, response_tx })
            .await
            .is_err()
        {
            self.show_error("Failed to send close command".to_string());
            return;
        }

        // Wait for response
        match response_rx.await {
            Ok(Ok(_worktree_path)) => {
                // Remove from local list
                self.sessions.retain(|s| s.id != id);
                self.terminal_buffers.remove(&id);
                self.scroll_offsets.remove(&id);

                // Adjust active_idx if needed
                if self.active_idx >= self.sessions.len() && !self.sessions.is_empty() {
                    self.active_idx = self.sessions.len() - 1;
                }

                // Adjust popup selection if needed
                if let Some(selected) = self.popup_state.session_list.selected()
                    && selected >= self.sessions.len()
                {
                    if self.sessions.is_empty() {
                        self.popup_state.session_list.select(None);
                    } else {
                        self.popup_state
                            .session_list
                            .select(Some(self.sessions.len() - 1));
                    }
                }
            }
            Ok(Err(e)) => self.show_error(e.to_string()),
            Err(_) => self.show_error("Session manager disconnected".to_string()),
        }
    }

    /// Refresh worktrees list from `SessionManager`
    async fn refresh_worktrees(&mut self) {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();
        if self
            .cmd_tx
            .send(SessionCommand::ListWorktrees { response_tx })
            .await
            .is_err()
        {
            return;
        }

        // Wait for response with timeout to avoid blocking
        let timeout = tokio::time::timeout(std::time::Duration::from_millis(100), response_rx);
        if let Ok(Ok(worktree_infos)) = timeout.await {
            // Convert WorktreeInfo to WorktreeItem
            self.worktrees = worktree_infos
                .into_iter()
                .map(|info| WorktreeItem::new(info.branch, info.path, info.status))
                .collect();
        }
    }

    async fn terminate_current_session(&mut self) -> Result<(), SessionError> {
        if let Some(session) = self.sessions.get(self.active_idx) {
            let id = session.id;
            let (response_tx, response_rx) = tokio::sync::oneshot::channel();
            self.cmd_tx
                .send(SessionCommand::Terminate { id, response_tx })
                .await
                .map_err(|_| {
                    SessionError::SpawnFailed(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "Failed to send terminate command",
                    ))
                })?;

            if let Ok(result) = response_rx.await {
                result?;
            }
        }
        Ok(())
    }

    fn switch_session(&mut self, idx: usize) {
        if idx < self.sessions.len() {
            self.active_idx = idx;
        }
    }

    fn next_session(&mut self) {
        if !self.sessions.is_empty() {
            self.active_idx = (self.active_idx + 1) % self.sessions.len();
        }
    }

    fn prev_session(&mut self) {
        if !self.sessions.is_empty() {
            self.active_idx = if self.active_idx == 0 {
                self.sessions.len() - 1
            } else {
                self.active_idx - 1
            };
        }
    }

    async fn send_input(&mut self, data: &[u8]) {
        if let Some(session) = self.sessions.get(self.active_idx)
            && let Err(e) = self
                .cmd_tx
                .send(SessionCommand::SendInput {
                    id: session.id,
                    data: data.to_vec(),
                })
                .await
        {
            tracing::error!("Failed to send input: {e}");
        }
    }

    fn scroll(&mut self, delta: i32) {
        if let Some(session) = self.sessions.get(self.active_idx) {
            let offset = self.scroll_offsets.entry(session.id).or_insert(0);
            if delta < 0 {
                *offset = offset.saturating_add(delta.unsigned_abs() as usize);
            } else {
                *offset = offset.saturating_sub(delta.unsigned_abs() as usize);
            }
        }
    }

    fn select_next(&mut self) {
        // Handle ActionSelectPopup state
        if let AppState::ActionSelectPopup { ref choices, .. } = self.state {
            self.action_select_state.select_next(choices.len());
            return;
        }
        match self.popup_state.section {
            PopupSection::Sessions => {
                if self.sessions.is_empty() {
                    return;
                }
                let current = self.popup_state.session_list.selected().unwrap_or(0);
                let next = (current + 1) % self.sessions.len();
                self.popup_state.session_list.select(Some(next));
            }
            PopupSection::Worktrees => {
                if self.worktrees.is_empty() {
                    return;
                }
                let current = self.popup_state.worktree_list.selected().unwrap_or(0);
                let next = (current + 1) % self.worktrees.len();
                self.popup_state.worktree_list.select(Some(next));
            }
            PopupSection::Issues => {
                if self.issues.is_empty() {
                    return;
                }
                let current = self.popup_state.issue_list.selected().unwrap_or(0);
                let next = (current + 1) % self.issues.len();
                self.popup_state.issue_list.select(Some(next));
            }
            PopupSection::BranchInput => {}
        }
    }

    fn select_prev(&mut self) {
        // Handle ActionSelectPopup state
        if let AppState::ActionSelectPopup { ref choices, .. } = self.state {
            self.action_select_state.select_prev(choices.len());
            return;
        }
        match self.popup_state.section {
            PopupSection::Sessions => {
                if self.sessions.is_empty() {
                    return;
                }
                let current = self.popup_state.session_list.selected().unwrap_or(0);
                let prev = if current == 0 {
                    self.sessions.len() - 1
                } else {
                    current - 1
                };
                self.popup_state.session_list.select(Some(prev));
            }
            PopupSection::Worktrees => {
                if self.worktrees.is_empty() {
                    return;
                }
                let current = self.popup_state.worktree_list.selected().unwrap_or(0);
                let prev = if current == 0 {
                    self.worktrees.len() - 1
                } else {
                    current - 1
                };
                self.popup_state.worktree_list.select(Some(prev));
            }
            PopupSection::Issues => {
                if self.issues.is_empty() {
                    return;
                }
                let current = self.popup_state.issue_list.selected().unwrap_or(0);
                let prev = if current == 0 {
                    self.issues.len() - 1
                } else {
                    current - 1
                };
                self.popup_state.issue_list.select(Some(prev));
            }
            PopupSection::BranchInput => {}
        }
    }

    /// Cross-section navigation: next item
    ///
    /// Cycle: `BranchInput` → `Sessions[0..n-1]` → `Worktrees[0..m-1]` → `Issues[0..k-1]` → `BranchInput`
    fn cross_section_next(&mut self) {
        match self.popup_state.section {
            PopupSection::BranchInput => {
                // BranchInput → Sessions[0] (or next non-empty section)
                if !self.sessions.is_empty() {
                    self.popup_state.section = PopupSection::Sessions;
                    self.popup_state.session_list.select(Some(0));
                } else if !self.worktrees.is_empty() {
                    self.popup_state.section = PopupSection::Worktrees;
                    self.popup_state.worktree_list.select(Some(0));
                } else if !self.issues.is_empty() {
                    self.popup_state.section = PopupSection::Issues;
                    self.popup_state.issue_list.select(Some(0));
                }
            }
            PopupSection::Sessions => {
                let current = self.popup_state.session_list.selected().unwrap_or(0);
                if current + 1 < self.sessions.len() {
                    self.popup_state.session_list.select(Some(current + 1));
                } else if !self.worktrees.is_empty() {
                    self.popup_state.section = PopupSection::Worktrees;
                    self.popup_state.worktree_list.select(Some(0));
                } else if !self.issues.is_empty() {
                    self.popup_state.section = PopupSection::Issues;
                    self.popup_state.issue_list.select(Some(0));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
            PopupSection::Worktrees => {
                let current = self.popup_state.worktree_list.selected().unwrap_or(0);
                if current + 1 < self.worktrees.len() {
                    self.popup_state.worktree_list.select(Some(current + 1));
                } else if !self.issues.is_empty() {
                    self.popup_state.section = PopupSection::Issues;
                    self.popup_state.issue_list.select(Some(0));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
            PopupSection::Issues => {
                let current = self.popup_state.issue_list.selected().unwrap_or(0);
                if current + 1 < self.issues.len() {
                    self.popup_state.issue_list.select(Some(current + 1));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
        }
    }

    /// Cross-section navigation: previous item
    ///
    /// Cycle: `BranchInput` → `Issues[k-1..0]` → `Worktrees[m-1..0]` → `Sessions[n-1..0]` → `BranchInput`
    fn cross_section_prev(&mut self) {
        match self.popup_state.section {
            PopupSection::BranchInput => {
                // BranchInput → Issues[last] (or previous non-empty section)
                if !self.issues.is_empty() {
                    self.popup_state.section = PopupSection::Issues;
                    self.popup_state
                        .issue_list
                        .select(Some(self.issues.len() - 1));
                } else if !self.worktrees.is_empty() {
                    self.popup_state.section = PopupSection::Worktrees;
                    self.popup_state
                        .worktree_list
                        .select(Some(self.worktrees.len() - 1));
                } else if !self.sessions.is_empty() {
                    self.popup_state.section = PopupSection::Sessions;
                    self.popup_state
                        .session_list
                        .select(Some(self.sessions.len() - 1));
                }
            }
            PopupSection::Sessions => {
                let current = self.popup_state.session_list.selected().unwrap_or(0);
                if current > 0 {
                    self.popup_state.session_list.select(Some(current - 1));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
            PopupSection::Worktrees => {
                let current = self.popup_state.worktree_list.selected().unwrap_or(0);
                if current > 0 {
                    self.popup_state.worktree_list.select(Some(current - 1));
                } else if !self.sessions.is_empty() {
                    self.popup_state.section = PopupSection::Sessions;
                    self.popup_state
                        .session_list
                        .select(Some(self.sessions.len() - 1));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
            PopupSection::Issues => {
                let current = self.popup_state.issue_list.selected().unwrap_or(0);
                if current > 0 {
                    self.popup_state.issue_list.select(Some(current - 1));
                } else if !self.worktrees.is_empty() {
                    self.popup_state.section = PopupSection::Worktrees;
                    self.popup_state
                        .worktree_list
                        .select(Some(self.worktrees.len() - 1));
                } else if !self.sessions.is_empty() {
                    self.popup_state.section = PopupSection::Sessions;
                    self.popup_state
                        .session_list
                        .select(Some(self.sessions.len() - 1));
                } else {
                    self.popup_state.section = PopupSection::BranchInput;
                }
            }
        }
    }

    /// Handle session event from manager
    #[allow(clippy::too_many_lines)]
    pub fn handle_session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Created {
                id,
                branch,
                auto_input,
            } => {
                // Create new session snapshot
                let name = format!("session-{}", self.sessions.len() + 1);
                self.sessions.push(SessionSnapshot {
                    id,
                    name,
                    status: SessionStatus::Running,
                    branch,
                });

                // Schedule auto-input if present
                if !auto_input.is_empty() {
                    // Store auto-input to be processed by TUI event loop
                    // Wait for "Claude Code" to appear before sending
                    self.pending_auto_input = Some((id, auto_input));
                    self.auto_input_ready = false;
                    self.auto_input_next_at = None;
                }

                // Create terminal buffer
                let parser = vt100::Parser::new(self.size.0, self.size.1, 1000);
                self.terminal_buffers.insert(id, parser);

                // Switch to new session
                self.active_idx = self.sessions.len() - 1;
            }
            SessionEvent::Output { id, data } => {
                if let Some(parser) = self.terminal_buffers.get_mut(&id) {
                    parser.process(&data);
                }
                // Reset scroll on new output
                self.scroll_offsets.insert(id, 0);

                // Detect "Claude Code" for auto-input ready state
                if let Some((session_id, _)) = &self.pending_auto_input
                    && *session_id == id
                    && !self.auto_input_ready
                {
                    const READY_MARKER: &[u8] = b"Claude Code";
                    if data.windows(READY_MARKER.len()).any(|w| w == READY_MARKER) {
                        self.auto_input_ready = true;
                        self.auto_input_next_at =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
                    }
                }
            }
            SessionEvent::TitleChanged { id, title } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
                    session.name = title;
                }
            }
            SessionEvent::Terminated { id, exit_code } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
                    session.status = SessionStatus::Terminated { exit_code };
                }

                // Show popup if currently viewing this session (and in Normal state)
                if matches!(self.state, AppState::Normal)
                    && self
                        .sessions
                        .get(self.active_idx)
                        .is_some_and(|s| s.id == id)
                {
                    self.state = AppState::SessionTerminatedPopup {
                        session_id: id,
                        exit_code,
                    };
                }
            }
            SessionEvent::Error { id, error } => {
                // Log error (could add notification here)
                tracing::error!("Session {id} error: {error}");
            }
            SessionEvent::WorktreesRefreshed { worktrees } => {
                self.worktrees = worktrees
                    .into_iter()
                    .map(|info| WorktreeItem::new(info.branch, info.path, info.status))
                    .collect();
                self.popup_state.loading = WorktreeLoadingState::Idle;
                if !self.worktrees.is_empty() && self.popup_state.worktree_list.selected().is_none()
                {
                    self.popup_state.worktree_list.select(Some(0));
                }
            }
            SessionEvent::WorktreeDeleted { path, result } => {
                self.popup_state.loading = WorktreeLoadingState::Idle;
                match result {
                    Ok(()) => {
                        // Remove deleted worktree from list locally
                        self.worktrees.retain(|w| w.path != path);
                        // Adjust selection if needed
                        if let Some(selected) = self.popup_state.worktree_list.selected() {
                            if selected >= self.worktrees.len() && !self.worktrees.is_empty() {
                                self.popup_state
                                    .worktree_list
                                    .select(Some(self.worktrees.len() - 1));
                            } else if self.worktrees.is_empty() {
                                self.popup_state.worktree_list.select(None);
                            }
                        }
                    }
                    Err(e) => {
                        self.show_error(e);
                    }
                }
            }
            SessionEvent::WorktreePulled { path, result } => {
                match result {
                    Ok(status) => {
                        if let Some(item) = self.worktrees.iter_mut().find(|w| w.path == path) {
                            item.status = status;
                        }
                    }
                    Err(e) => self.show_error(e),
                }
                self.popup_state.loading = WorktreeLoadingState::Idle;
            }
            SessionEvent::HookReceived { event } => {
                // Increment notification count for attention events
                if event.requires_attention() {
                    self.notifications += 1;
                    // Ring bell if enabled
                    if self.terminal_bell
                        && let Err(e) = TerminalBell::ring()
                    {
                        tracing::warn!("Failed to ring bell: {}", e);
                    }
                }
                // Log event for debugging
                tracing::debug!(
                    "Received hook event: {:?} from session {}",
                    event.event_type,
                    event.session_id
                );
            }
            SessionEvent::IssuesFetched { result } => match result {
                Ok(issues) => {
                    self.issues = issues
                        .into_iter()
                        .map(|i| IssueItem::new(i.number, &i.title, i.labels_display()))
                        .collect();
                    if !self.issues.is_empty() {
                        self.popup_state.issue_list.select(Some(0));
                    }
                }
                Err(e) => {
                    tracing::warn!("Failed to fetch issues: {e}");
                }
            },
            SessionEvent::IssueFetched { issue_number } => {
                // Phase 1 complete: transition to generating actions phase
                if let AppState::IssueLoading {
                    issue_number: current_issue,
                    ..
                } = self.state
                    && current_issue == issue_number
                {
                    self.state = AppState::IssueLoading {
                        issue_number,
                        phase: IssueLoadingPhase::GeneratingActions,
                    };
                }
            }
            SessionEvent::IssueActionsFetched {
                issue_number,
                result,
            } => match result {
                Ok(choices) if !choices.is_empty() => {
                    self.state = AppState::ActionSelectPopup {
                        issue_number,
                        choices,
                    };
                    self.action_select_state = ActionSelectPopupState::new();
                    self.action_select_state.list_state.select(Some(0));
                }
                Ok(_) => {
                    self.show_error("No action choices generated".to_string());
                    self.state = AppState::Normal;
                }
                Err(e) => {
                    self.show_error(format!("Failed to generate actions: {e}"));
                    self.state = AppState::Normal;
                }
            },
        }
    }

    /// Process pending auto-input for newly created sessions.
    ///
    /// Waits for "Claude Code" to appear in output before sending input.
    /// Sends input data to the PTY with configurable delays between steps.
    async fn process_pending_auto_input(&mut self) {
        use std::time::{Duration, Instant};

        // Check if we have pending auto-input
        let Some((session_id, ref mut steps)) = self.pending_auto_input else {
            return;
        };

        // Wait for "Claude Code" to appear (ready state)
        if !self.auto_input_ready {
            return;
        }

        // Check if we're still waiting for delay (100ms after ready, or between steps)
        if let Some(next_at) = self.auto_input_next_at
            && Instant::now() < next_at
        {
            return;
        }

        // Get the first step
        let Some(step) = steps.first().cloned() else {
            // No more steps, clear pending
            self.pending_auto_input = None;
            self.auto_input_ready = false;
            self.auto_input_next_at = None;
            return;
        };

        // Send the input to PTY
        let _ = self
            .cmd_tx
            .send(SessionCommand::SendInput {
                id: session_id,
                data: step.data,
            })
            .await;

        // Remove the processed step
        steps.remove(0);

        // Set up next delay or clear if done
        if steps.is_empty() {
            self.pending_auto_input = None;
            self.auto_input_ready = false;
            self.auto_input_next_at = None;
        } else if let Some(next_step) = steps.first() {
            self.auto_input_next_at =
                Some(Instant::now() + Duration::from_millis(next_step.delay_ms));
        }
    }

    /// Render UI
    #[allow(clippy::too_many_lines)]
    pub fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();

        // Layout: Tab bar | Terminal | Status bar
        let chunks = Layout::vertical([
            Constraint::Length(1), // Tab bar
            Constraint::Min(1),    // Terminal
            Constraint::Length(1), // Status bar
        ])
        .split(area);

        // Render tab bar
        let tabs: Vec<TabItem> = self
            .sessions
            .iter()
            .map(|s| TabItem::new(&s.name, StatusIndicator::from(&s.status)))
            .collect();
        let tab_bar = TabBar::new(&tabs, self.active_idx);
        frame.render_widget(tab_bar, chunks[0]);

        // Render terminal view
        if let Some(session) = self.sessions.get(self.active_idx)
            && let Some(parser) = self.terminal_buffers.get(&session.id)
        {
            let scroll_offset = self.scroll_offsets.get(&session.id).copied().unwrap_or(0);
            let terminal_view = TerminalView::new(parser).scroll_offset(scroll_offset);
            frame.render_widget(terminal_view, chunks[1]);
        }

        // Render status bar
        let mut status_bar = StatusBar::new(self.sessions.len(), self.max_sessions)
            .notifications(self.notifications);
        if let Some(session) = self.sessions.get(self.active_idx) {
            status_bar = status_bar.active_session(&session.name);
            if let Some(branch) = &session.branch {
                status_bar = status_bar.active_branch(branch);
            }
        }
        frame.render_widget(status_bar, chunks[2]);

        // Render popup overlay if needed
        match self.state {
            AppState::WorkspacePopup => {
                let popup_area = centered_rect(60, 70, area);
                let worktrees = self.worktrees.clone();
                let session_items: Vec<SessionItem> = self
                    .sessions
                    .iter()
                    .map(|s| {
                        SessionItem::new(&s.name, StatusIndicator::from(&s.status))
                            .branch(s.branch.clone())
                    })
                    .collect();
                let input = self.popup_state.input.clone();
                let cursor = self.popup_state.cursor;
                let section = self.popup_state.section;
                let issues: Vec<_> = self
                    .issues
                    .iter()
                    .map(|i| IssueItem::new(i.number, &i.title, &i.labels))
                    .collect();
                let popup = WorkspacePopup::new(
                    &session_items,
                    &worktrees,
                    &issues,
                    &input,
                    cursor,
                    section,
                );
                frame.render_stateful_widget(popup, popup_area, &mut self.popup_state);
            }
            AppState::ConfirmQuit => {
                let popup_area = centered_rect(40, 20, area);
                let mut popup = ConfirmQuitPopup::new();
                if self.quit_selected_yes {
                    popup = popup.select_yes();
                }
                frame.render_widget(popup, popup_area);
            }
            AppState::ErrorPopup { ref message, .. } => {
                let popup_area = centered_rect(50, 30, area);
                let popup = ErrorPopup::new(message);
                frame.render_widget(popup, popup_area);
            }
            AppState::SessionTerminatedPopup {
                session_id,
                exit_code,
            } => {
                let popup_area = centered_rect(50, 25, area);
                let session_name = self
                    .sessions
                    .iter()
                    .find(|s| s.id == session_id)
                    .map_or("Session", |s| &s.name);
                let popup = SessionTerminatedPopup::new(session_name, exit_code);
                frame.render_widget(popup, popup_area);
            }
            AppState::IssueLoading {
                issue_number,
                phase,
            } => {
                use ratatui::layout::Alignment;
                use ratatui::style::{Color, Style};
                use ratatui::widgets::{Block, Borders, Clear, Paragraph, StatefulWidget};
                use throbber_widgets_tui::{Throbber, WhichUse};

                // Show loading popup with phase-specific message + throbber
                let popup_area = centered_rect(50, 7, area);
                let block = Block::default()
                    .title(format!(" Issue #{issue_number} "))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan));

                // Compute inner area before rendering block
                let inner = block.inner(popup_area);
                frame.render_widget(Clear, popup_area);
                frame.render_widget(block, popup_area);

                // Split inner into message area and hint area
                let chunks = ratatui::layout::Layout::vertical([
                    ratatui::layout::Constraint::Length(1), // spacing
                    ratatui::layout::Constraint::Length(1), // throbber + message
                    ratatui::layout::Constraint::Length(1), // spacing
                    ratatui::layout::Constraint::Length(1), // hint
                ])
                .split(inner);

                // Render throbber with phase message
                let throbber = Throbber::default()
                    .label(phase.message())
                    .style(Style::default().fg(Color::Cyan))
                    .throbber_style(Style::default().fg(Color::Yellow))
                    .use_type(WhichUse::Spin);
                StatefulWidget::render(
                    throbber,
                    chunks[1],
                    frame.buffer_mut(),
                    &mut self.issue_loading_throbber,
                );

                // Render hint
                let hint = Paragraph::new("[Esc: cancel]")
                    .style(Style::default().fg(Color::DarkGray))
                    .alignment(Alignment::Center);
                frame.render_widget(hint, chunks[3]);
            }
            AppState::ActionSelectPopup {
                issue_number,
                ref choices,
            } => {
                let popup_area = centered_rect(80, 40, area);
                let popup = ActionSelectPopup::new(issue_number, choices);
                frame.render_stateful_widget(popup, popup_area, &mut self.action_select_state);
            }
            AppState::ConfirmPermissions {
                ref branch,
                selected_yes,
                ..
            } => {
                let popup_area = centered_rect(60, 35, area);
                let popup = if selected_yes {
                    ConfirmPermissionsPopup::new(branch).select_yes()
                } else {
                    ConfirmPermissionsPopup::new(branch).select_no()
                };
                frame.render_widget(popup, popup_area);
            }
            AppState::Normal => {}
        }
    }

    /// Run main event loop
    pub async fn run(
        &mut self,
        mut event_rx: mpsc::Receiver<SessionEvent>,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> anyhow::Result<()> {
        use crossterm::event::{poll, read};
        use std::time::Duration;

        // Initial render
        terminal.draw(|f| self.render(f))?;

        loop {
            // Handle session events (non-blocking)
            while let Ok(event) = event_rx.try_recv() {
                self.handle_session_event(event);
            }

            // Process pending auto-input
            self.process_pending_auto_input().await;

            // Poll for crossterm events
            if poll(Duration::from_millis(16))? {
                let event = read()?;
                if let Some(action) = self.handle_event(&event) {
                    self.dispatch(action).await?;
                }
            }

            // Animate throbbers when loading
            if self.popup_state.loading != WorktreeLoadingState::Idle {
                self.popup_state.throbber_state.calc_next();
            }
            if matches!(self.state, AppState::IssueLoading { .. }) {
                self.issue_loading_throbber.calc_next();
            }

            // Check quit
            if self.should_quit {
                break;
            }

            // Render
            terminal.draw(|f| self.render(f))?;
        }

        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::worktree::GitWorktreeStatus;
    use std::path::PathBuf;
    use tokio::sync::mpsc;

    fn create_test_app() -> (TuiApp, mpsc::Receiver<SessionCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::channel(16);
        let app = TuiApp::new(cmd_tx, 10, false, vec![]); // Disable bell, no default args
        (app, cmd_rx)
    }

    // === Test infrastructure helpers ===

    /// Create app with pre-populated sessions
    fn create_test_app_with_sessions(count: usize) -> (TuiApp, mpsc::Receiver<SessionCommand>) {
        let (mut app, rx) = create_test_app();
        for i in 0..count {
            let id = SessionId::new_v4();
            app.sessions.push(SessionSnapshot {
                id,
                name: format!("session-{i}"),
                status: SessionStatus::Running,
                branch: Some(format!("feature/{i}")),
            });
            app.terminal_buffers
                .insert(id, vt100::Parser::new(24, 80, 1000));
        }
        if !app.sessions.is_empty() {
            app.popup_state.session_list.select(Some(0));
        }
        (app, rx)
    }

    /// Create app with pre-populated worktrees
    fn create_test_app_with_worktrees(count: usize) -> (TuiApp, mpsc::Receiver<SessionCommand>) {
        let (mut app, rx) = create_test_app();
        for i in 0..count {
            app.worktrees.push(WorktreeItem::new(
                format!("branch-{i}"),
                PathBuf::from(format!("/path/worktree/{i}")),
                GitWorktreeStatus::default(),
            ));
        }
        if !app.worktrees.is_empty() {
            app.popup_state.worktree_list.select(Some(0));
        }
        (app, rx)
    }

    /// Create terminated session for testing
    fn create_terminated_session(id: SessionId, name: &str) -> SessionSnapshot {
        SessionSnapshot {
            id,
            name: name.to_string(),
            status: SessionStatus::Terminated { exit_code: Some(0) },
            branch: None,
        }
    }

    /// Create `HookEvent` for testing
    fn create_test_hook_event(
        event_type: crate::hooks::HookEventType,
        requires_attention: bool,
    ) -> crate::hooks::HookEvent {
        use serde_json::json;
        let payload = if requires_attention {
            json!({
                "hook_event_name": "Notification",
                "type": "permission_prompt",
                "message": "Test notification"
            })
        } else {
            json!({
                "hook_event_name": event_type.as_hook_name()
            })
        };
        crate::hooks::HookEvent::from_payload(SessionId::new_v4(), payload).unwrap()
    }

    #[test]
    fn test_initial_state_normal() {
        let (app, _rx) = create_test_app();
        assert_eq!(app.state(), &AppState::Normal);
    }

    #[test]
    fn test_ctrl_s_shows_workspace_popup() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::ShowWorkspacePopup));
    }

    #[test]
    fn test_ctrl_q_shows_confirm() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::ShowConfirmQuit));
    }

    #[test]
    fn test_esc_hides_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::HidePopup));
    }

    #[test]
    fn test_ctrl_t_forwards_to_session() {
        // Ctrl-t no longer creates session (deprecated)
        // Instead, it forwards as Ctrl code to session
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        // Ctrl+t = ASCII 20 (t=116, 116 - 'a' + 1 = 20)
        assert_eq!(action, Some(AppAction::SendInput(vec![20])));
    }

    #[test]
    fn test_ctrl_w_terminates_session() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::TerminateCurrentSession));
    }

    #[test]
    fn test_ctrl_n_next_session() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::NextSession));
    }

    #[test]
    fn test_ctrl_p_prev_session() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::PrevSession));
    }

    #[test]
    fn test_session_created_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        assert_eq!(app.sessions.len(), 1);
        assert_eq!(app.sessions[0].id, id);
        assert!(app.terminal_buffers.contains_key(&id));
    }

    #[test]
    fn test_session_output_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        // Create session first
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        // Send output
        app.handle_session_event(SessionEvent::Output {
            id,
            data: b"Hello".to_vec(),
        });

        // Check buffer was updated
        let parser = app.terminal_buffers.get(&id).unwrap();
        let screen = parser.screen();
        let mut content = String::new();
        for col in 0..5 {
            if let Some(cell) = screen.cell(0, col) {
                content.push_str(&cell.contents());
            }
        }
        assert_eq!(content, "Hello");
    }

    #[test]
    fn test_session_title_changed_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });
        app.handle_session_event(SessionEvent::TitleChanged {
            id,
            title: "My Session".to_string(),
        });

        assert_eq!(app.sessions[0].name, "My Session");
    }

    #[test]
    fn test_session_terminated_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });
        app.handle_session_event(SessionEvent::Terminated {
            id,
            exit_code: Some(0),
        });

        assert!(matches!(
            app.sessions[0].status,
            SessionStatus::Terminated { exit_code: Some(0) }
        ));
    }

    #[test]
    fn test_next_session_wraps() {
        let (mut app, _rx) = create_test_app();

        // Create 3 sessions
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        app.active_idx = 2;
        app.next_session();
        assert_eq!(app.active_idx, 0);
    }

    #[test]
    fn test_prev_session_wraps() {
        let (mut app, _rx) = create_test_app();

        // Create 3 sessions
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        app.active_idx = 0;
        app.prev_session();
        assert_eq!(app.active_idx, 2);
    }

    #[test]
    fn test_switch_session() {
        let (mut app, _rx) = create_test_app();

        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        app.switch_session(1);
        assert_eq!(app.active_idx, 1);

        // Out of bounds should not change
        app.switch_session(10);
        assert_eq!(app.active_idx, 1);
    }

    #[test]
    fn test_scroll() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        app.scroll(-5);
        assert_eq!(app.scroll_offsets.get(&id), Some(&5));

        app.scroll(3);
        assert_eq!(app.scroll_offsets.get(&id), Some(&2));

        app.scroll(10);
        assert_eq!(app.scroll_offsets.get(&id), Some(&0));
    }

    #[test]
    fn test_confirm_quit_yes() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmQuit;

        let key = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::ConfirmQuit));
    }

    #[test]
    fn test_confirm_quit_no() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmQuit;

        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::HidePopup));
    }

    #[test]
    fn test_workspace_popup_session_navigation() {
        let (mut app, _rx) = create_test_app();

        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        // Select next
        app.select_next();
        assert_eq!(app.popup_state.session_list.selected(), Some(1));

        // Select prev
        app.select_prev();
        assert_eq!(app.popup_state.session_list.selected(), Some(0));

        // Wrap around
        app.select_prev();
        assert_eq!(app.popup_state.session_list.selected(), Some(2));
    }

    #[tokio::test]
    async fn test_dispatch_hide_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::HidePopup).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_show_workspace_popup() {
        let (mut app, _rx) = create_test_app();

        app.dispatch(AppAction::ShowWorkspacePopup).await.unwrap();
        assert_eq!(app.state, AppState::WorkspacePopup);
    }

    #[tokio::test]
    async fn test_dispatch_confirm_quit() {
        let (mut app, _rx) = create_test_app();

        app.dispatch(AppAction::ConfirmQuit).await.unwrap();
        assert!(app.should_quit());
    }

    // New workspace popup action tests
    #[tokio::test]
    async fn test_dispatch_input_char() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::InputChar('f')).await.unwrap();
        app.dispatch(AppAction::InputChar('o')).await.unwrap();
        app.dispatch(AppAction::InputChar('o')).await.unwrap();

        assert_eq!(app.popup_state.input, "foo");
        assert_eq!(app.popup_state.cursor, 3);
    }

    #[tokio::test]
    async fn test_dispatch_input_backspace() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::InputChar('a')).await.unwrap();
        app.dispatch(AppAction::InputChar('b')).await.unwrap();
        app.dispatch(AppAction::InputBackspace).await.unwrap();

        assert_eq!(app.popup_state.input, "a");
    }

    #[tokio::test]
    async fn test_dispatch_next_prev_popup_section() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);

        app.dispatch(AppAction::NextPopupSection).await.unwrap();
        assert_eq!(app.popup_state.section, PopupSection::Sessions);

        app.dispatch(AppAction::NextPopupSection).await.unwrap();
        assert_eq!(app.popup_state.section, PopupSection::Worktrees);

        app.dispatch(AppAction::PrevPopupSection).await.unwrap();
        assert_eq!(app.popup_state.section, PopupSection::Sessions);
    }

    #[test]
    fn test_workspace_popup_tab_switches_section() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::NextPopupSection));
    }

    #[test]
    fn test_workspace_popup_branch_input_enter() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;
        app.popup_state.input = "feature/test".to_string();

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(
            action,
            Some(AppAction::CreateSessionWithBranch(
                "feature/test".to_string()
            ))
        );
    }

    #[test]
    fn test_workspace_popup_branch_input_enter_empty() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;
        // input is empty by default

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);

        // Empty input should not create session
        assert_eq!(action, None);
    }

    // === Phase 2: Additional coverage tests ===

    #[test]
    fn test_session_count() {
        let (mut app, _rx) = create_test_app();
        assert_eq!(app.session_count(), 0);

        app.handle_session_event(SessionEvent::Created {
            id: SessionId::new_v4(),
            branch: None,
            auto_input: Vec::new(),
        });
        assert_eq!(app.session_count(), 1);
    }

    #[test]
    fn test_set_size() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        app.set_size(50, 120);
        assert_eq!(app.size, (50, 120));
    }

    #[test]
    fn test_handle_event_key() {
        let (mut app, _rx) = create_test_app();
        let event = Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
        let action = app.handle_event(&event);
        assert_eq!(action, Some(AppAction::ShowConfirmQuit));
    }

    #[test]
    fn test_handle_event_mouse_scroll() {
        let (mut app, _rx) = create_test_app();
        let event = Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        let action = app.handle_event(&event);
        assert_eq!(action, Some(AppAction::Scroll(-3)));
    }

    #[test]
    fn test_handle_event_resize() {
        let (mut app, _rx) = create_test_app();
        let event = Event::Resize(100, 40);
        let action = app.handle_event(&event);
        assert_eq!(action, Some(AppAction::ResizeTerminal(40, 100)));
    }

    // Key forwarding tests (normal mode)
    #[test]
    fn test_key_forward_enter() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(vec![b'\r'])));
    }

    #[test]
    fn test_key_forward_backspace() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(vec![0x7f])));
    }

    #[test]
    fn test_key_forward_tab() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(vec![b'\t'])));
    }

    #[test]
    fn test_key_forward_backtab() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[Z".to_vec())));
    }

    #[test]
    fn test_key_forward_escape() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(vec![0x1b])));
    }

    #[test]
    fn test_key_forward_arrows() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[A".to_vec())));

        let action = app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[B".to_vec())));

        let action = app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[C".to_vec())));

        let action = app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[D".to_vec())));
    }

    #[test]
    fn test_key_forward_home_end() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[H".to_vec())));

        let action = app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[F".to_vec())));
    }

    #[test]
    fn test_key_forward_page_up_down() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::Scroll(-10)));

        let action = app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::Scroll(10)));
    }

    #[test]
    fn test_key_forward_delete() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(b"\x1b[3~".to_vec())));
    }

    // Mouse handler tests
    #[test]
    fn test_mouse_click_tab_bar() {
        let (mut app, _rx) = create_test_app();
        // Create 3 sessions
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        // Click on first tab (row 0, column 0)
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        let action = app.handle_mouse(mouse);
        assert_eq!(action, Some(AppAction::SwitchSession(0)));

        // Click on second tab (row 0, column 15+)
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: TAB_WIDTH,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        let action = app.handle_mouse(mouse);
        assert_eq!(action, Some(AppAction::SwitchSession(1)));
    }

    #[test]
    fn test_mouse_click_tab_bar_out_of_bounds() {
        let (mut app, _rx) = create_test_app();
        app.handle_session_event(SessionEvent::Created {
            id: SessionId::new_v4(),
            branch: None,
            auto_input: Vec::new(),
        });

        // Click beyond existing tabs
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: TAB_WIDTH * 5,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        let action = app.handle_mouse(mouse);
        assert_eq!(action, None);
    }

    #[test]
    fn test_mouse_click_not_tab_bar() {
        let (mut app, _rx) = create_test_app();
        app.handle_session_event(SessionEvent::Created {
            id: SessionId::new_v4(),
            branch: None,
            auto_input: Vec::new(),
        });

        // Click below tab bar
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 5,
            modifiers: KeyModifiers::NONE,
        };
        let action = app.handle_mouse(mouse);
        assert_eq!(action, None);
    }

    #[test]
    fn test_mouse_scroll_up_down() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(action, Some(AppAction::Scroll(-3)));

        let action = app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(action, Some(AppAction::Scroll(3)));
    }

    #[test]
    fn test_mouse_drag_returns_none() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(action, None);
    }

    #[test]
    fn test_mouse_moved_returns_none() {
        let (mut app, _rx) = create_test_app();

        let action = app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(action, None);
    }

    // dispatch() tests
    #[tokio::test]
    async fn test_dispatch_switch_session() {
        let (mut app, _rx) = create_test_app();
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }

        app.dispatch(AppAction::SwitchSession(1)).await.unwrap();
        assert_eq!(app.active_idx, 1);
    }

    #[tokio::test]
    async fn test_dispatch_next_prev_session() {
        let (mut app, _rx) = create_test_app();
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }
        app.active_idx = 0;

        app.dispatch(AppAction::NextSession).await.unwrap();
        assert_eq!(app.active_idx, 1);

        app.dispatch(AppAction::PrevSession).await.unwrap();
        assert_eq!(app.active_idx, 0);
    }

    #[tokio::test]
    async fn test_dispatch_scroll() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        app.dispatch(AppAction::Scroll(-5)).await.unwrap();
        assert_eq!(app.scroll_offsets.get(&id), Some(&5));
    }

    #[tokio::test]
    async fn test_dispatch_resize_terminal() {
        let (mut app, mut rx) = create_test_app();
        let id = SessionId::new_v4();
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        app.dispatch(AppAction::ResizeTerminal(50, 120))
            .await
            .unwrap();
        assert_eq!(app.size, (50, 120));

        // Should send resize command to session
        if let Ok(SessionCommand::Resize { rows, cols, .. }) = rx.try_recv() {
            assert_eq!(rows, 50);
            assert_eq!(cols, 120);
        }
    }

    #[tokio::test]
    async fn test_dispatch_toggle_quit_selection() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmQuit;
        app.quit_selected_yes = false;

        app.dispatch(AppAction::ToggleQuitSelection).await.unwrap();
        assert!(app.quit_selected_yes);

        app.dispatch(AppAction::ToggleQuitSelection).await.unwrap();
        assert!(!app.quit_selected_yes);
    }

    #[tokio::test]
    async fn test_dispatch_select_next_prev() {
        let (mut app, _rx) = create_test_app();
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        app.dispatch(AppAction::SelectNext).await.unwrap();
        assert_eq!(app.popup_state.session_list.selected(), Some(1));

        app.dispatch(AppAction::SelectPrev).await.unwrap();
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[tokio::test]
    async fn test_dispatch_confirm_selection() {
        let (mut app, _rx) = create_test_app();
        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
                branch: None,
                auto_input: Vec::new(),
            });
        }
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(2));

        app.dispatch(AppAction::ConfirmSelection).await.unwrap();
        assert_eq!(app.active_idx, 2);
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_send_input() {
        let (mut app, mut rx) = create_test_app();
        let id = SessionId::new_v4();
        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        app.dispatch(AppAction::SendInput(b"hello".to_vec()))
            .await
            .unwrap();

        if let Ok(SessionCommand::SendInput { data, .. }) = rx.try_recv() {
            assert_eq!(data, b"hello");
        }
    }

    #[tokio::test]
    async fn test_dispatch_input_cursor_left_right() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::InputChar('a')).await.unwrap();
        app.dispatch(AppAction::InputChar('b')).await.unwrap();
        assert_eq!(app.popup_state.cursor, 2);

        app.dispatch(AppAction::InputCursorLeft).await.unwrap();
        assert_eq!(app.popup_state.cursor, 1);

        app.dispatch(AppAction::InputCursorRight).await.unwrap();
        assert_eq!(app.popup_state.cursor, 2);
    }

    // Workspace popup section-specific key tests
    #[test]
    fn test_workspace_popup_backtab() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::PrevPopupSection));
    }

    #[test]
    fn test_workspace_popup_ctrl_q_shows_confirm() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::ShowConfirmQuit));
    }

    #[test]
    fn test_workspace_popup_branch_input_keys() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;

        let action = app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::InputChar('x')));

        let action = app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::InputBackspace));

        let action = app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::InputCursorLeft));

        let action = app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::InputCursorRight));
    }

    #[test]
    fn test_workspace_popup_session_section_keys() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;

        let action = app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SelectNext));

        let action = app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SelectPrev));

        let action = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::ConfirmSelection));
    }

    #[test]
    fn test_workspace_popup_worktree_section_keys() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;

        // Add worktree item for testing
        app.worktrees.push(WorktreeItem::new(
            "test-branch",
            PathBuf::from("/path/to/worktree"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.worktree_list.select(Some(0));

        let action = app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::SelectNext));

        let action = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            action,
            Some(AppAction::AdoptWorktree {
                path: PathBuf::from("/path/to/worktree")
            })
        );

        let action = app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(
            action,
            Some(AppAction::DeleteWorktree {
                path: PathBuf::from("/path/to/worktree")
            })
        );

        let action = app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
        assert_eq!(
            action,
            Some(AppAction::PullWorktree {
                path: PathBuf::from("/path/to/worktree")
            })
        );
    }

    #[test]
    fn test_workspace_popup_worktree_no_selection() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;
        // No worktrees, no selection

        let action = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(action, None);

        let action = app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(action, None);
    }

    #[test]
    fn test_confirm_quit_toggle() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmQuit;

        let action = app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::ToggleQuitSelection));

        let action = app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::ToggleQuitSelection));

        let action = app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(action, Some(AppAction::ToggleQuitSelection));
    }

    #[test]
    fn test_session_error_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });
        // Error event should be logged (no state change)
        app.handle_session_event(SessionEvent::Error {
            id,
            error: "Test error".to_string(),
        });

        // Session should still exist
        assert_eq!(app.sessions.len(), 1);
    }

    // Worktree section navigation tests
    #[test]
    fn test_select_next_worktrees_section() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;

        // Add worktrees
        for i in 0..3 {
            app.worktrees.push(WorktreeItem::new(
                format!("branch-{i}"),
                PathBuf::from(format!("/path/{i}")),
                GitWorktreeStatus::default(),
            ));
        }
        app.popup_state.worktree_list.select(Some(0));

        app.select_next();
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1));

        app.select_next();
        assert_eq!(app.popup_state.worktree_list.selected(), Some(2));

        // Wrap around
        app.select_next();
        assert_eq!(app.popup_state.worktree_list.selected(), Some(0));
    }

    #[test]
    fn test_select_prev_worktrees_section() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;

        for i in 0..3 {
            app.worktrees.push(WorktreeItem::new(
                format!("branch-{i}"),
                PathBuf::from(format!("/path/{i}")),
                GitWorktreeStatus::default(),
            ));
        }
        app.popup_state.worktree_list.select(Some(0));

        // Wrap around backward
        app.select_prev();
        assert_eq!(app.popup_state.worktree_list.selected(), Some(2));

        app.select_prev();
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1));
    }

    #[test]
    fn test_select_next_empty_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::Worktrees;
        // No worktrees
        app.select_next();
        // Should not panic, selection stays None
        assert_eq!(app.popup_state.worktree_list.selected(), None);
    }

    #[test]
    fn test_select_next_branch_input_noop() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::BranchInput;
        // select_next should do nothing in BranchInput section
        app.select_next();
        app.select_prev();
        // No assertion needed, just verify no panic
    }

    #[test]
    fn test_next_session_empty() {
        let (mut app, _rx) = create_test_app();
        // No sessions
        app.next_session();
        assert_eq!(app.active_idx, 0);
    }

    #[test]
    fn test_prev_session_empty() {
        let (mut app, _rx) = create_test_app();
        // No sessions
        app.prev_session();
        assert_eq!(app.active_idx, 0);
    }

    #[test]
    fn test_scroll_no_session() {
        let (mut app, _rx) = create_test_app();
        // No sessions, scroll should do nothing
        app.scroll(-5);
        assert!(app.scroll_offsets.is_empty());
    }

    // === Additional edge case tests ===

    #[test]
    fn test_handle_event_focus_gained() {
        let (mut app, _rx) = create_test_app();
        let event = Event::FocusGained;
        let action = app.handle_event(&event);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_event_focus_lost() {
        let (mut app, _rx) = create_test_app();
        let event = Event::FocusLost;
        let action = app.handle_event(&event);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_event_paste() {
        let (mut app, _rx) = create_test_app();
        let event = Event::Paste("test".to_string());
        let action = app.handle_event(&event);
        assert_eq!(action, None);
    }

    #[test]
    fn test_ctrl_nonchar_key_returns_none() {
        let (mut app, _rx) = create_test_app();
        // Ctrl+F1 (non-char key with Ctrl)
        let key = KeyEvent::new(KeyCode::F(1), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_unhandled_key_code_returns_none() {
        let (mut app, _rx) = create_test_app();
        // F12 without Ctrl
        let key = KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_key_forward_regular_char() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(b"x".to_vec())));
    }

    #[test]
    fn test_ctrl_t_sends_ascii_20() {
        let (mut app, _rx) = create_test_app();
        // Ctrl+t (ASCII 20)
        let key = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SendInput(vec![20])));
    }

    #[test]
    fn test_workspace_popup_unhandled_key_in_branch_input() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;

        // Unhandled key like F5
        let key = KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_workspace_popup_up_down_in_branch_input() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;

        // Up/Down in branch input should be None (no list to navigate)
        let action = app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(action, None);

        let action = app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(action, None);
    }

    #[test]
    fn test_confirm_quit_unhandled_key() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmQuit;

        // Unhandled key like F5
        let key = KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    // === Error popup tests ===

    #[test]
    fn test_error_popup_esc_dismisses() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ErrorPopup {
            message: "test error".to_string(),
            previous: PreviousState::Normal,
        };

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::DismissError));
    }

    #[test]
    fn test_error_popup_enter_dismisses() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ErrorPopup {
            message: "test error".to_string(),
            previous: PreviousState::Normal,
        };

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::DismissError));
    }

    #[test]
    fn test_error_popup_unhandled_key() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ErrorPopup {
            message: "test error".to_string(),
            previous: PreviousState::Normal,
        };

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[tokio::test]
    async fn test_dispatch_dismiss_error_to_normal() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ErrorPopup {
            message: "test error".to_string(),
            previous: PreviousState::Normal,
        };

        app.dispatch(AppAction::DismissError).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_dismiss_error_to_workspace_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ErrorPopup {
            message: "test error".to_string(),
            previous: PreviousState::WorkspacePopup,
        };

        app.dispatch(AppAction::DismissError).await.unwrap();
        assert_eq!(app.state, AppState::WorkspacePopup);
    }

    #[test]
    fn test_show_error_from_normal() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::Normal;

        app.show_error("test error".to_string());

        assert!(matches!(
            app.state,
            AppState::ErrorPopup {
                previous: PreviousState::Normal,
                ..
            }
        ));
    }

    #[test]
    fn test_show_error_from_workspace_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.show_error("test error".to_string());

        assert!(matches!(
            app.state,
            AppState::ErrorPopup {
                previous: PreviousState::WorkspacePopup,
                ..
            }
        ));
    }

    #[test]
    fn test_previous_state_default() {
        assert_eq!(PreviousState::default(), PreviousState::Normal);
    }

    #[test]
    fn test_worktree_pulled_updates_status() {
        let (mut app, _rx) = create_test_app();
        let path = PathBuf::from("/test/worktree");

        // Add a worktree item
        app.worktrees.push(WorktreeItem {
            display_name: "worktree".to_string(),
            branch: "main".to_string(),
            path: path.clone(),
            status: GitWorktreeStatus::default(),
        });

        // Simulate WorktreePulled event with new status
        let new_status = GitWorktreeStatus {
            dirty: true,
            ahead: 2,
            behind: 1,
            detached: false,
            no_upstream: false,
        };
        app.handle_session_event(SessionEvent::WorktreePulled {
            path: path.clone(),
            result: Ok(new_status.clone()),
        });

        // Status should be updated
        assert_eq!(app.worktrees[0].status, new_status);
        assert_eq!(app.popup_state.loading, WorktreeLoadingState::Idle);
    }

    #[test]
    fn test_worktree_pulled_error_shows_error() {
        let (mut app, _rx) = create_test_app();
        let path = PathBuf::from("/test/worktree");

        app.handle_session_event(SessionEvent::WorktreePulled {
            path,
            result: Err("Pull failed".to_string()),
        });

        assert!(matches!(app.state, AppState::ErrorPopup { .. }));
        assert_eq!(app.popup_state.loading, WorktreeLoadingState::Idle);
    }

    // === Emacs-style navigation tests ===

    #[test]
    fn test_workspace_popup_ctrl_g_hides_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::HidePopup));
    }

    #[test]
    fn test_workspace_popup_ctrl_n_cross_section_next() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CrossSectionNext));
    }

    #[test]
    fn test_workspace_popup_ctrl_p_cross_section_prev() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        let key = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CrossSectionPrev));
    }

    #[test]
    fn test_workspace_popup_ctrl_m_confirm_in_sessions() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::ConfirmSelection));
    }

    #[test]
    fn test_workspace_popup_ctrl_m_confirm_in_branch_input_empty() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;
        app.popup_state.input.clear();

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_workspace_popup_ctrl_m_confirm_in_branch_input_with_text() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::BranchInput;
        app.popup_state.input = "feature-branch".to_string();

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(
            action,
            Some(AppAction::CreateSessionWithBranch(
                "feature-branch".to_string()
            ))
        );
    }

    #[test]
    fn test_workspace_popup_ctrl_m_confirm_in_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;
        app.worktrees.push(WorktreeItem::new(
            "test-branch",
            PathBuf::from("/path/to/worktree"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.worktree_list.select(Some(0));

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(
            action,
            Some(AppAction::AdoptWorktree {
                path: PathBuf::from("/path/to/worktree")
            })
        );
    }

    #[test]
    fn test_cross_section_next_from_branch_input_to_sessions() {
        let (mut app, _rx) = create_test_app();
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_from_branch_input_to_worktrees_no_sessions() {
        let (mut app, _rx) = create_test_app();
        app.sessions.clear();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Worktrees);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_within_sessions() {
        let (mut app, _rx) = create_test_app();
        // Add two sessions
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-2".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(1));
    }

    #[test]
    fn test_cross_section_next_sessions_to_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0)); // Last session

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Worktrees);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_sessions_to_branch_input_no_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.clear();
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[test]
    fn test_cross_section_next_worktrees_wrap_to_branch_input() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[test]
    fn test_cross_section_prev_from_branch_input_to_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Worktrees);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_prev_from_branch_input_to_sessions_no_worktrees() {
        let (mut app, _rx) = create_test_app();
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.worktrees.clear();
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_prev_within_sessions() {
        let (mut app, _rx) = create_test_app();
        // Add two sessions
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-2".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(1));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_prev_sessions_to_branch_input() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[test]
    fn test_cross_section_prev_worktrees_to_sessions() {
        let (mut app, _rx) = create_test_app();
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_prev_worktrees_to_branch_input_no_sessions() {
        let (mut app, _rx) = create_test_app();
        app.sessions.clear();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[tokio::test]
    async fn test_dispatch_cross_section_next() {
        let (mut app, _rx) = create_test_app();
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.popup_state.section = PopupSection::BranchInput;

        app.dispatch(AppAction::CrossSectionNext).await.unwrap();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
    }

    #[tokio::test]
    async fn test_dispatch_cross_section_prev() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::BranchInput;

        app.dispatch(AppAction::CrossSectionPrev).await.unwrap();

        assert_eq!(app.popup_state.section, PopupSection::Worktrees);
    }

    // Session close tests
    #[test]
    fn test_session_terminated_popup_shows_on_active_session() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id,
            branch: None,
            auto_input: Vec::new(),
        });

        // Terminate the active session
        app.handle_session_event(SessionEvent::Terminated {
            id,
            exit_code: Some(0),
        });

        // Should show termination popup
        assert!(matches!(
            app.state,
            AppState::SessionTerminatedPopup {
                session_id,
                exit_code: Some(0)
            } if session_id == id
        ));
    }

    #[test]
    fn test_session_terminated_popup_not_shown_for_inactive_session() {
        let (mut app, _rx) = create_test_app();
        let id1 = SessionId::new_v4();
        let id2 = SessionId::new_v4();

        app.handle_session_event(SessionEvent::Created {
            id: id1,
            branch: None,
            auto_input: Vec::new(),
        });
        app.handle_session_event(SessionEvent::Created {
            id: id2,
            branch: None,
            auto_input: Vec::new(),
        });

        // Switch to first session (id1)
        app.active_idx = 0;

        // Terminate id2 (not active)
        app.handle_session_event(SessionEvent::Terminated {
            id: id2,
            exit_code: Some(0),
        });

        // Should NOT show popup for non-active session
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_session_terminated_popup_key_close_lowercase() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.sessions.push(SessionSnapshot {
            id,
            name: "test".to_string(),
            status: SessionStatus::Terminated { exit_code: Some(0) },
            branch: None,
        });
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::CloseSession { id }));
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_session_terminated_popup_key_close_uppercase() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.sessions.push(SessionSnapshot {
            id,
            name: "test".to_string(),
            status: SessionStatus::Terminated { exit_code: Some(0) },
            branch: None,
        });
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Char('C'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::CloseSession { id }));
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_session_terminated_popup_key_keep_uppercase() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Char('N'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, None);
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_session_terminated_popup_unhandled_key() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        // Unhandled key returns None, state unchanged
        assert_eq!(action, None);
        assert!(matches!(app.state, AppState::SessionTerminatedPopup { .. }));
    }

    #[test]
    fn test_session_terminated_popup_key_keep() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, None);
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_session_terminated_popup_key_esc() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();
        app.state = AppState::SessionTerminatedPopup {
            session_id: id,
            exit_code: Some(0),
        };

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, None);
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_close_session_only_for_terminated() {
        let (mut app, _rx) = create_test_app();
        let id_running = SessionId::new_v4();
        let id_terminated = SessionId::new_v4();

        app.sessions.push(SessionSnapshot {
            id: id_running,
            name: "running".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.sessions.push(SessionSnapshot {
            id: id_terminated,
            name: "terminated".to_string(),
            status: SessionStatus::Terminated { exit_code: Some(0) },
            branch: None,
        });

        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;

        // Select running session - 'd' should return None
        app.popup_state.session_list.select(Some(0));
        let key = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);

        // Select terminated session - 'd' should return CloseSession
        app.popup_state.session_list.select(Some(1));
        let key = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CloseSession { id: id_terminated }));
    }

    #[test]
    fn test_session_section_unhandled_key() {
        let (mut app, _rx) = create_test_app();
        app.sessions.push(SessionSnapshot {
            id: SessionId::new_v4(),
            name: "test".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        // Unhandled key in session section
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_worktree_section_up_key() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch-1",
            PathBuf::from("/path/1"),
            GitWorktreeStatus::default(),
        ));
        app.worktrees.push(WorktreeItem::new(
            "branch-2",
            PathBuf::from("/path/2"),
            GitWorktreeStatus::default(),
        ));
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(1));

        // Up key in worktree section
        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectPrev));
    }

    #[test]
    fn test_worktree_section_unhandled_key() {
        let (mut app, _rx) = create_test_app();
        app.worktrees.push(WorktreeItem::new(
            "branch-1",
            PathBuf::from("/path/1"),
            GitWorktreeStatus::default(),
        ));
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(0));

        // Unhandled key in worktree section
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    // === Phase 2: render() snapshot tests ===
    mod render_snapshots {
        use super::*;
        use insta::assert_snapshot;
        use ratatui::{Terminal, backend::TestBackend};

        /// Render app to string buffer for snapshot testing
        fn render_app_to_string(app: &mut TuiApp, width: u16, height: u16) -> String {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|f| app.render(f)).unwrap();
            let buffer = terminal.backend().buffer().clone();
            crate::tui::test_utils::buffer_to_snapshot(&buffer)
        }

        #[test]
        fn render_normal_empty_sessions() {
            let (mut app, _rx) = create_test_app();
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_normal_with_sessions() {
            let (mut app, _rx) = create_test_app_with_sessions(3);
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_workspace_popup() {
            let (mut app, _rx) = create_test_app_with_sessions(2);
            app.state = AppState::WorkspacePopup;
            app.popup_state.section = PopupSection::Sessions;
            app.popup_state.session_list.select(Some(0));
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_confirm_quit_popup() {
            let (mut app, _rx) = create_test_app();
            app.state = AppState::ConfirmQuit;
            app.quit_selected_yes = false;
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_confirm_quit_yes_selected() {
            let (mut app, _rx) = create_test_app();
            app.state = AppState::ConfirmQuit;
            app.quit_selected_yes = true;
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_error_popup() {
            let (mut app, _rx) = create_test_app();
            app.state = AppState::ErrorPopup {
                message: "Failed to create worktree: branch already exists".to_string(),
                previous: PreviousState::WorkspacePopup,
            };
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_session_terminated_popup() {
            let (mut app, _rx) = create_test_app();
            let id = SessionId::new_v4();
            app.sessions.push(SessionSnapshot {
                id,
                name: "feature-auth".to_string(),
                status: SessionStatus::Terminated { exit_code: Some(0) },
                branch: Some("feature/auth".to_string()),
            });
            app.terminal_buffers
                .insert(id, vt100::Parser::new(24, 80, 1000));
            app.state = AppState::SessionTerminatedPopup {
                session_id: id,
                exit_code: Some(0),
            };
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_with_terminal_content() {
            let (mut app, _rx) = create_test_app();
            let id = SessionId::new_v4();
            app.handle_session_event(SessionEvent::Created {
                id,
                branch: None,
                auto_input: Vec::new(),
            });
            app.handle_session_event(SessionEvent::Output {
                id,
                data: b"$ ls\r\nfile1.txt\r\nfile2.txt".to_vec(),
            });
            let output = render_app_to_string(&mut app, 80, 24);
            assert_snapshot!(output);
        }

        #[test]
        fn render_status_bar_with_branch() {
            let (mut app, _rx) = create_test_app();
            let id = SessionId::new_v4();
            app.sessions.push(SessionSnapshot {
                id,
                name: "test-session".to_string(),
                status: SessionStatus::Running,
                branch: Some("feature/auth".to_string()),
            });
            app.terminal_buffers
                .insert(id, vt100::Parser::new(24, 80, 1000));
            let output = render_app_to_string(&mut app, 80, 24);
            // Branch is styled with Gray color, so each char has [Gy] prefix
            // Check for presence of branch name parts (styled)
            assert!(output.contains("[Gy]f"));
            assert!(output.contains("[Gy]a"));
            assert!(output.contains("[Gy]u"));
            assert!(output.contains("[Gy]t"));
            assert!(output.contains("[Gy]h"));
        }

        #[test]
        fn render_notifications_badge() {
            let (mut app, _rx) = create_test_app_with_sessions(1);
            app.notifications = 5;
            let output = render_app_to_string(&mut app, 80, 24);
            // Verify notification count visible
            assert!(output.contains('5'));
        }
    }

    // === Phase 3: SessionEvent handler tests ===

    // WorktreesRefreshed tests
    #[test]
    fn test_worktrees_refreshed_updates_list() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.loading = WorktreeLoadingState::Fetching;

        let worktrees = vec![
            crate::worktree::WorktreeInfo {
                branch: "main".to_string(),
                path: PathBuf::from("/path/1"),
                status: GitWorktreeStatus::default(),
            },
            crate::worktree::WorktreeInfo {
                branch: "feature".to_string(),
                path: PathBuf::from("/path/2"),
                status: GitWorktreeStatus {
                    dirty: true,
                    ..Default::default()
                },
            },
        ];

        app.handle_session_event(SessionEvent::WorktreesRefreshed { worktrees });

        assert_eq!(app.worktrees.len(), 2);
        assert_eq!(app.popup_state.loading, WorktreeLoadingState::Idle);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(0));
    }

    #[test]
    fn test_worktrees_refreshed_preserves_selection_when_valid() {
        let (mut app, _rx) = create_test_app_with_worktrees(3);
        app.popup_state.worktree_list.select(Some(1));

        let worktrees = vec![
            crate::worktree::WorktreeInfo {
                branch: "new-1".to_string(),
                path: PathBuf::from("/new/1"),
                status: GitWorktreeStatus::default(),
            },
            crate::worktree::WorktreeInfo {
                branch: "new-2".to_string(),
                path: PathBuf::from("/new/2"),
                status: GitWorktreeStatus::default(),
            },
        ];

        app.handle_session_event(SessionEvent::WorktreesRefreshed { worktrees });

        // Selection at 1 remains valid (2 items, index 1 valid)
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1));
    }

    #[test]
    fn test_worktrees_refreshed_empty_list() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.worktree_list.select(Some(0));

        app.handle_session_event(SessionEvent::WorktreesRefreshed { worktrees: vec![] });

        assert!(app.worktrees.is_empty());
        // Selection should remain (no auto-clear in current impl)
    }

    // WorktreeDeleted tests
    #[test]
    fn test_worktree_deleted_success_removes_from_list() {
        let (mut app, _rx) = create_test_app();
        let path = PathBuf::from("/test/worktree");
        app.worktrees.push(WorktreeItem::new(
            "branch",
            path.clone(),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.worktree_list.select(Some(0));
        app.popup_state.loading = WorktreeLoadingState::Deleting { path: path.clone() };

        app.handle_session_event(SessionEvent::WorktreeDeleted {
            path,
            result: Ok(()),
        });

        assert!(app.worktrees.is_empty());
        assert_eq!(app.popup_state.loading, WorktreeLoadingState::Idle);
        assert_eq!(app.popup_state.worktree_list.selected(), None);
    }

    #[test]
    fn test_worktree_deleted_adjusts_selection_down() {
        let (mut app, _rx) = create_test_app_with_worktrees(3);
        let path = app.worktrees[2].path.clone();
        app.popup_state.worktree_list.select(Some(2)); // Last item selected
        app.popup_state.loading = WorktreeLoadingState::Deleting { path: path.clone() };

        app.handle_session_event(SessionEvent::WorktreeDeleted {
            path,
            result: Ok(()),
        });

        assert_eq!(app.worktrees.len(), 2);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1)); // Adjusted to last valid
    }

    #[test]
    fn test_worktree_deleted_error_shows_error_popup() {
        let (mut app, _rx) = create_test_app_with_worktrees(1);
        let path = app.worktrees[0].path.clone();
        app.popup_state.loading = WorktreeLoadingState::Deleting { path: path.clone() };

        app.handle_session_event(SessionEvent::WorktreeDeleted {
            path,
            result: Err("Worktree has uncommitted changes".to_string()),
        });

        assert!(matches!(app.state, AppState::ErrorPopup { .. }));
        assert_eq!(app.worktrees.len(), 1); // Not removed
        assert_eq!(app.popup_state.loading, WorktreeLoadingState::Idle);
    }

    #[test]
    fn test_worktree_deleted_middle_item_selection_stays() {
        let (mut app, _rx) = create_test_app_with_worktrees(5);
        let path = app.worktrees[2].path.clone();
        app.popup_state.worktree_list.select(Some(1)); // Select item before deleted

        app.handle_session_event(SessionEvent::WorktreeDeleted {
            path,
            result: Ok(()),
        });

        assert_eq!(app.worktrees.len(), 4);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1)); // Unchanged
    }

    // HookReceived tests
    #[test]
    fn test_hook_received_notification_increments_count() {
        let (mut app, _rx) = create_test_app();
        app.notifications = 0;

        let event = create_test_hook_event(crate::hooks::HookEventType::Notification, true);
        app.handle_session_event(SessionEvent::HookReceived { event });

        assert_eq!(app.notifications, 1);
    }

    #[test]
    fn test_hook_received_non_attention_no_increment() {
        let (mut app, _rx) = create_test_app();
        app.notifications = 0;

        // PreToolUse doesn't require attention
        let event = create_test_hook_event(crate::hooks::HookEventType::PreToolUse, false);
        app.handle_session_event(SessionEvent::HookReceived { event });

        assert_eq!(app.notifications, 0);
    }

    #[test]
    fn test_hook_received_with_bell_enabled() {
        // Note: Can't test actual bell output, but can verify no panic
        let (cmd_tx, _rx) = mpsc::channel(16);
        let mut app = TuiApp::new(cmd_tx, 10, true, vec![]); // bell enabled

        let event = create_test_hook_event(crate::hooks::HookEventType::Notification, true);
        app.handle_session_event(SessionEvent::HookReceived { event });

        assert_eq!(app.notifications, 1);
    }

    #[test]
    fn test_hook_received_multiple_events() {
        let (mut app, _rx) = create_test_app();

        for _ in 0..5 {
            let event = create_test_hook_event(crate::hooks::HookEventType::Notification, true);
            app.handle_session_event(SessionEvent::HookReceived { event });
        }

        assert_eq!(app.notifications, 5);
    }

    // === Phase 4: dispatch() async tests ===

    #[tokio::test]
    async fn test_dispatch_delete_worktree() {
        let (mut app, mut rx) = create_test_app_with_worktrees(1);
        let path = app.worktrees[0].path.clone();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::DeleteWorktree { path: path.clone() })
            .await
            .unwrap();

        assert!(matches!(
            app.popup_state.loading,
            WorktreeLoadingState::Deleting { .. }
        ));

        // Verify command sent
        if let Ok(SessionCommand::DeleteWorktreeAsync { path: cmd_path }) = rx.try_recv() {
            assert_eq!(cmd_path, path);
        } else {
            panic!("Expected DeleteWorktreeAsync command");
        }
    }

    #[tokio::test]
    async fn test_dispatch_pull_worktree() {
        let (mut app, mut rx) = create_test_app_with_worktrees(1);
        let path = app.worktrees[0].path.clone();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::PullWorktree { path: path.clone() })
            .await
            .unwrap();

        assert!(matches!(
            app.popup_state.loading,
            WorktreeLoadingState::Pulling { .. }
        ));

        if let Ok(SessionCommand::PullWorktreeAsync { path: cmd_path }) = rx.try_recv() {
            assert_eq!(cmd_path, path);
        } else {
            panic!("Expected PullWorktreeAsync command");
        }
    }

    #[tokio::test]
    async fn test_dispatch_close_session_success() {
        let (mut app, mut rx) = create_test_app();
        let id = SessionId::new_v4();
        app.sessions
            .push(create_terminated_session(id, "terminated"));
        app.terminal_buffers
            .insert(id, vt100::Parser::new(24, 80, 1000));
        app.scroll_offsets.insert(id, 5);
        app.popup_state.session_list.select(Some(0));

        let handle = tokio::spawn(async move {
            if let Some(SessionCommand::CloseSession {
                id: cmd_id,
                response_tx,
            }) = rx.recv().await
            {
                assert_eq!(cmd_id, id);
                let _ = response_tx.send(Ok(Some(PathBuf::from("/worktree/path"))));
            }
        });

        app.dispatch(AppAction::CloseSession { id }).await.unwrap();

        assert!(app.sessions.is_empty());
        assert!(!app.terminal_buffers.contains_key(&id));
        assert!(!app.scroll_offsets.contains_key(&id));
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_dispatch_close_session_adjusts_active_idx() {
        let (mut app, mut rx) = create_test_app();
        let id1 = SessionId::new_v4();
        let id2 = SessionId::new_v4();
        app.sessions.push(create_terminated_session(id1, "s1"));
        app.sessions.push(create_terminated_session(id2, "s2"));
        app.terminal_buffers
            .insert(id1, vt100::Parser::new(24, 80, 1000));
        app.terminal_buffers
            .insert(id2, vt100::Parser::new(24, 80, 1000));
        app.active_idx = 1; // Second session active

        let handle = tokio::spawn(async move {
            if let Some(SessionCommand::CloseSession { response_tx, .. }) = rx.recv().await {
                let _ = response_tx.send(Ok(None));
            }
        });

        app.dispatch(AppAction::CloseSession { id: id2 })
            .await
            .unwrap(); // Remove active

        assert_eq!(app.active_idx, 0); // Adjusted
        assert_eq!(app.sessions.len(), 1);
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_dispatch_close_session_error() {
        let (mut app, mut rx) = create_test_app();
        let id = SessionId::new_v4();
        app.sessions.push(create_terminated_session(id, "test"));

        let handle = tokio::spawn(async move {
            if let Some(SessionCommand::CloseSession { response_tx, .. }) = rx.recv().await {
                let _ = response_tx.send(Err(SessionError::NotFound { id: id.to_string() }));
            }
        });

        app.dispatch(AppAction::CloseSession { id }).await.unwrap();

        assert!(matches!(app.state, AppState::ErrorPopup { .. }));
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_dispatch_close_session_adjusts_popup_selection() {
        let (mut app, mut rx) = create_test_app();
        for i in 0..3 {
            let id = SessionId::new_v4();
            app.sessions
                .push(create_terminated_session(id, &format!("s{i}")));
            app.terminal_buffers
                .insert(id, vt100::Parser::new(24, 80, 1000));
        }
        app.popup_state.session_list.select(Some(2)); // Select last
        let id_to_close = app.sessions[2].id;

        let handle = tokio::spawn(async move {
            if let Some(SessionCommand::CloseSession { response_tx, .. }) = rx.recv().await {
                let _ = response_tx.send(Ok(None));
            }
        });

        app.dispatch(AppAction::CloseSession { id: id_to_close })
            .await
            .unwrap();

        assert_eq!(app.popup_state.session_list.selected(), Some(1)); // Adjusted
        handle.await.unwrap();
    }

    // === Phase 5: Edge case tests ===

    #[tokio::test]
    async fn test_dispatch_terminate_current_session_no_sessions() {
        let (mut app, _rx) = create_test_app();
        // No sessions - should not error
        app.dispatch(AppAction::TerminateCurrentSession)
            .await
            .unwrap();
    }

    // === Phase 6: default_args tests ===

    #[test]
    fn test_new_stores_default_args() {
        let (cmd_tx, _rx) = mpsc::channel(16);
        let args = vec!["--dangerously-skip-permissions".to_string()];
        let app = TuiApp::new(cmd_tx, 10, false, args.clone());
        assert_eq!(app.default_args(), &args);
    }

    #[tokio::test]
    async fn test_create_session_uses_default_args() {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(16);
        let args = vec!["--model".to_string(), "opus".to_string()];
        let mut app = TuiApp::new(cmd_tx, 10, false, args.clone());
        app.set_size(24, 80);

        let handle = tokio::spawn(async move {
            match cmd_rx.recv().await {
                Some(SessionCommand::Create {
                    args, response_tx, ..
                }) => {
                    let _ = response_tx.send(Ok(SessionId::new_v4()));
                    args
                }
                _ => vec![],
            }
        });

        let _ = app.create_session_with_branch(None).await;
        let received_args = handle.await.unwrap();
        assert_eq!(received_args, args);
    }

    #[tokio::test]
    async fn test_adopt_worktree_uses_default_args() {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(16);
        let args = vec!["--dangerously-skip-permissions".to_string()];
        let mut app = TuiApp::new(cmd_tx, 10, false, args.clone());
        app.set_size(24, 80);

        let handle = tokio::spawn(async move {
            match cmd_rx.recv().await {
                Some(SessionCommand::CreateFromWorktree {
                    args, response_tx, ..
                }) => {
                    let _ = response_tx.send(Ok(SessionId::new_v4()));
                    args
                }
                _ => vec![],
            }
        });

        let _ = app.adopt_worktree(Path::new("/tmp/test")).await;
        let received_args = handle.await.unwrap();
        assert_eq!(received_args, args);
    }

    // === Phase 7: GitHub Issue Integration tests (PR #94) ===

    #[test]
    fn test_issue_loading_phase_messages() {
        assert_eq!(
            IssueLoadingPhase::FetchingIssue.message(),
            "Fetching issue..."
        );
        assert_eq!(
            IssueLoadingPhase::GeneratingActions.message(),
            "Generating actions..."
        );
    }

    #[test]
    fn test_issue_loading_phase_default() {
        let phase = IssueLoadingPhase::default();
        assert_eq!(phase, IssueLoadingPhase::FetchingIssue);
    }

    #[test]
    fn test_handle_key_action_select_popup_esc() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_action_select_popup_ctrl_g() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_action_select_popup_navigation() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        // Up arrow
        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectPrev));

        // Down arrow
        let key = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectNext));

        // k
        let key = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectPrev));

        // j
        let key = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectNext));

        // Ctrl+p
        let key = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectPrev));

        // Ctrl+n
        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
        assert_eq!(app.handle_key(key), Some(AppAction::SelectNext));
    }

    #[test]
    fn test_handle_key_action_select_popup_enter_with_selection() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![
            ActionChoice {
                branch: "feat/test".to_string(),
                action: ActionType::Implement,
                prompt: "Test #42".to_string(),
            },
            ActionChoice {
                branch: "survey/test".to_string(),
                action: ActionType::Survey,
                prompt: "Survey #42".to_string(),
            },
        ];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };
        app.action_select_state.list_state.select(Some(0));

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectActionChoice { index: 0 }));
    }

    #[test]
    fn test_handle_key_action_select_popup_enter_no_selection() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };
        // No selection

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_confirm_permissions_y() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::ConfirmDangerousPermissions));
    }

    #[test]
    fn test_handle_key_confirm_permissions_n() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_confirm_permissions_esc() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_confirm_permissions_toggle() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::TogglePermissionsChoice));
    }

    #[test]
    fn test_handle_key_confirm_permissions_ctrl_m_yes() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        // Ctrl+m confirms when Yes is selected
        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::ConfirmDangerousPermissions));
    }

    #[test]
    fn test_handle_key_confirm_permissions_ctrl_m_no() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        // Ctrl+m cancels when No is selected
        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_issue_loading_ctrl_g() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        let key = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[tokio::test]
    async fn test_dispatch_toggle_permissions_choice() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        app.dispatch(AppAction::TogglePermissionsChoice)
            .await
            .unwrap();

        if let AppState::ConfirmPermissions { selected_yes, .. } = app.state {
            assert!(selected_yes);
        } else {
            panic!("Expected ConfirmPermissions state");
        }
    }

    #[tokio::test]
    async fn test_dispatch_cancel_issue_flow_from_issue_loading() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        app.dispatch(AppAction::CancelIssueFlow).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_cancel_issue_flow_from_action_select() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        app.dispatch(AppAction::CancelIssueFlow).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_cancel_issue_flow_from_confirm_permissions() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        app.dispatch(AppAction::CancelIssueFlow).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_select_issue() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;

        app.dispatch(AppAction::SelectIssue { number: 42 })
            .await
            .unwrap();

        // Should transition to IssueLoading
        assert!(matches!(
            app.state,
            AppState::IssueLoading {
                issue_number: 42,
                ..
            }
        ));
    }

    #[test]
    fn test_app_state_issue_loading_equality() {
        let state1 = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };
        let state2 = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };
        assert_eq!(state1, state2);
    }

    #[test]
    fn test_app_state_action_select_popup_equality() {
        use crate::github::{ActionChoice, ActionType};

        let choices = vec![ActionChoice {
            branch: "feat/test".to_string(),
            action: ActionType::Implement,
            prompt: "Test".to_string(),
        }];

        let state1 = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: choices.clone(),
        };
        let state2 = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };
        assert_eq!(state1, state2);
    }

    #[tokio::test]
    async fn test_dispatch_select_action_choice() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![
            ActionChoice {
                branch: "feat/issue-42".to_string(),
                action: ActionType::Implement,
                prompt: "Implement #42".to_string(),
            },
            ActionChoice {
                branch: "survey/issue-42".to_string(),
                action: ActionType::Survey,
                prompt: "Survey #42".to_string(),
            },
        ];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };

        app.dispatch(AppAction::SelectActionChoice { index: 0 })
            .await
            .unwrap();

        // Should transition to ConfirmPermissions with first choice
        if let AppState::ConfirmPermissions {
            branch,
            prompt,
            selected_yes,
        } = &app.state
        {
            assert_eq!(branch, "feat/issue-42");
            assert_eq!(prompt, "Implement #42");
            assert!(!selected_yes);
        } else {
            panic!("Expected ConfirmPermissions state");
        }
    }

    #[tokio::test]
    async fn test_dispatch_select_action_choice_out_of_bounds() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![ActionChoice {
            branch: "feat/test".to_string(),
            action: ActionType::Implement,
            prompt: "Test".to_string(),
        }];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };

        // Out of bounds index should not crash
        app.dispatch(AppAction::SelectActionChoice { index: 10 })
            .await
            .unwrap();

        // State should remain unchanged
        assert!(matches!(app.state, AppState::ActionSelectPopup { .. }));
    }

    #[tokio::test]
    async fn test_dispatch_confirm_dangerous_permissions() {
        let (mut app, mut rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/issue-42".to_string(),
            prompt: "Implement #42".to_string(),
            selected_yes: true,
        };

        // Spawn handler for CreateWithAutoInput command
        let handle = tokio::spawn(async move {
            if let Some(SessionCommand::CreateWithAutoInput {
                branch_name,
                auto_input,
                response_tx,
                ..
            }) = rx.recv().await
            {
                assert_eq!(branch_name, Some("feat/issue-42".to_string()));
                assert!(!auto_input.is_empty());
                let _ = response_tx.send(Ok(SessionId::new_v4()));
            }
        });

        app.dispatch(AppAction::ConfirmDangerousPermissions)
            .await
            .unwrap();

        // State should transition to Normal
        assert_eq!(app.state, AppState::Normal);
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_dispatch_action_select_navigation() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![
            ActionChoice {
                branch: "feat/1".to_string(),
                action: ActionType::Implement,
                prompt: "1".to_string(),
            },
            ActionChoice {
                branch: "feat/2".to_string(),
                action: ActionType::Implement,
                prompt: "2".to_string(),
            },
            ActionChoice {
                branch: "feat/3".to_string(),
                action: ActionType::Implement,
                prompt: "3".to_string(),
            },
        ];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };
        app.action_select_state.list_state.select(Some(0));

        // SelectNext
        app.dispatch(AppAction::SelectNext).await.unwrap();
        assert_eq!(app.action_select_state.selected(), Some(1));

        // SelectPrev
        app.dispatch(AppAction::SelectPrev).await.unwrap();
        assert_eq!(app.action_select_state.selected(), Some(0));
    }

    // === Phase 7: Additional Issue Section Tests (Coverage Improvement) ===

    /// Helper: create app with pre-populated issues
    #[allow(clippy::cast_possible_truncation)]
    fn create_test_app_with_issues(count: usize) -> (TuiApp, mpsc::Receiver<SessionCommand>) {
        let (mut app, rx) = create_test_app();
        for i in 0..count {
            app.issues.push(IssueItem::new(
                (i + 1) as u32,
                format!("Issue {}", i + 1),
                "",
            ));
        }
        if !app.issues.is_empty() {
            app.popup_state.issue_list.select(Some(0));
        }
        (app, rx)
    }

    #[test]
    fn test_handle_key_issue_section_down() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;

        let key = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectNext));
    }

    #[test]
    fn test_handle_key_issue_section_up() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(2));

        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectPrev));
    }

    #[test]
    fn test_handle_key_issue_section_enter_with_selection() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(1));

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectIssue { number: 2 }));
    }

    #[test]
    fn test_handle_key_issue_section_enter_no_selection() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;
        // No issues, no selection

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_issue_section_unhandled() {
        let (mut app, _rx) = create_test_app_with_issues(1);
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_select_next_issues_section() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        app.select_next();
        assert_eq!(app.popup_state.issue_list.selected(), Some(1));

        app.select_next();
        assert_eq!(app.popup_state.issue_list.selected(), Some(2));

        // Wrap around
        app.select_next();
        assert_eq!(app.popup_state.issue_list.selected(), Some(0));
    }

    #[test]
    fn test_select_prev_issues_section() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        // Wrap around backward
        app.select_prev();
        assert_eq!(app.popup_state.issue_list.selected(), Some(2));

        app.select_prev();
        assert_eq!(app.popup_state.issue_list.selected(), Some(1));
    }

    #[test]
    fn test_select_next_empty_issues() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::Issues;
        // No issues
        app.select_next();
        assert_eq!(app.popup_state.issue_list.selected(), None);
    }

    #[test]
    fn test_select_prev_empty_issues() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::Issues;
        // No issues
        app.select_prev();
        assert_eq!(app.popup_state.issue_list.selected(), None);
    }

    // === IssuesFetched Event Tests ===

    #[test]
    fn test_issues_fetched_success() {
        use crate::github::{GitHubIssue, IssueState};

        let (mut app, _rx) = create_test_app();
        let issues = vec![
            GitHubIssue {
                number: 1,
                title: "First issue".to_string(),
                body: String::new(),
                labels: vec![],
                state: IssueState::Open,
            },
            GitHubIssue {
                number: 2,
                title: "Second issue".to_string(),
                body: "Body".to_string(),
                labels: vec![],
                state: IssueState::Open,
            },
        ];

        app.handle_session_event(SessionEvent::IssuesFetched { result: Ok(issues) });

        assert_eq!(app.issues.len(), 2);
        assert_eq!(app.issues[0].number, 1);
        assert_eq!(app.issues[1].number, 2);
        assert_eq!(app.popup_state.issue_list.selected(), Some(0));
    }

    #[test]
    fn test_issues_fetched_empty() {
        let (mut app, _rx) = create_test_app();

        app.handle_session_event(SessionEvent::IssuesFetched { result: Ok(vec![]) });

        assert!(app.issues.is_empty());
        assert_eq!(app.popup_state.issue_list.selected(), None);
    }

    #[test]
    fn test_issues_fetched_error() {
        let (mut app, _rx) = create_test_app();

        app.handle_session_event(SessionEvent::IssuesFetched {
            result: Err("Network error".to_string()),
        });

        // Should not crash, issues remain empty
        assert!(app.issues.is_empty());
    }

    // === IssueFetched Event Tests ===

    #[test]
    fn test_issue_fetched_transitions_to_generating() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        app.handle_session_event(SessionEvent::IssueFetched { issue_number: 42 });

        assert!(matches!(
            app.state,
            AppState::IssueLoading {
                issue_number: 42,
                phase: IssueLoadingPhase::GeneratingActions
            }
        ));
    }

    #[test]
    fn test_issue_fetched_wrong_issue_number_ignored() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        // Different issue number should be ignored
        app.handle_session_event(SessionEvent::IssueFetched { issue_number: 99 });

        // State unchanged
        assert!(matches!(
            app.state,
            AppState::IssueLoading {
                issue_number: 42,
                phase: IssueLoadingPhase::FetchingIssue
            }
        ));
    }

    #[test]
    fn test_issue_fetched_not_in_loading_state() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::Normal;

        // Should not crash when not in loading state
        app.handle_session_event(SessionEvent::IssueFetched { issue_number: 42 });

        assert_eq!(app.state, AppState::Normal);
    }

    // === IssueActionsFetched Event Tests ===

    #[test]
    fn test_issue_actions_fetched_success() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::GeneratingActions,
        };

        let choices = vec![
            ActionChoice {
                branch: "feat/issue-42".to_string(),
                action: ActionType::Implement,
                prompt: "Implement #42".to_string(),
            },
            ActionChoice {
                branch: "survey/issue-42".to_string(),
                action: ActionType::Survey,
                prompt: "Survey #42".to_string(),
            },
        ];

        app.handle_session_event(SessionEvent::IssueActionsFetched {
            issue_number: 42,
            result: Ok(choices),
        });

        if let AppState::ActionSelectPopup {
            issue_number,
            choices,
        } = &app.state
        {
            assert_eq!(*issue_number, 42);
            assert_eq!(choices.len(), 2);
        } else {
            panic!("Expected ActionSelectPopup state");
        }
        assert_eq!(app.action_select_state.selected(), Some(0));
    }

    #[test]
    fn test_issue_actions_fetched_empty() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::GeneratingActions,
        };

        app.handle_session_event(SessionEvent::IssueActionsFetched {
            issue_number: 42,
            result: Ok(vec![]),
        });

        // Returns to Normal state after empty choices
        // Note: show_error is called but state is overwritten to Normal
        assert_eq!(app.state, AppState::Normal);
    }

    #[test]
    fn test_issue_actions_fetched_error() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::GeneratingActions,
        };

        app.handle_session_event(SessionEvent::IssueActionsFetched {
            issue_number: 42,
            result: Err("Claude API error".to_string()),
        });

        // Returns to Normal state after error
        // Note: show_error is called but state is overwritten to Normal
        assert_eq!(app.state, AppState::Normal);
    }

    // === Cross-Section Navigation with Issues ===

    #[test]
    fn test_cross_section_next_from_branch_input_to_issues_only() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.sessions.clear();
        app.worktrees.clear();
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_from_sessions_to_issues_no_worktrees() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.worktrees.clear();
        app.popup_state.section = PopupSection::Sessions;
        app.popup_state.session_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_from_worktrees_to_issues() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.worktrees.push(WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Worktrees;
        app.popup_state.worktree_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_next_within_issues() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(1));
    }

    #[test]
    fn test_cross_section_next_issues_wrap_to_branch_input() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(1)); // Last issue

        app.cross_section_next();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[test]
    fn test_cross_section_prev_from_branch_input_to_issues() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.popup_state.section = PopupSection::BranchInput;

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(2)); // Last issue
    }

    #[test]
    fn test_cross_section_prev_within_issues() {
        let (mut app, _rx) = create_test_app_with_issues(3);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(2));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Issues);
        assert_eq!(app.popup_state.issue_list.selected(), Some(1));
    }

    #[test]
    fn test_cross_section_prev_issues_to_worktrees() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.worktrees.push(WorktreeItem::new(
            "branch-1",
            PathBuf::from("/path/1"),
            GitWorktreeStatus::default(),
        ));
        app.worktrees.push(WorktreeItem::new(
            "branch-2",
            PathBuf::from("/path/2"),
            GitWorktreeStatus::default(),
        ));
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Worktrees);
        assert_eq!(app.popup_state.worktree_list.selected(), Some(1)); // Last worktree
    }

    #[test]
    fn test_cross_section_prev_issues_to_sessions_no_worktrees() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.sessions.push(SessionSnapshot {
            id: uuid::Uuid::new_v4(),
            name: "session-1".to_string(),
            status: SessionStatus::Running,
            branch: None,
        });
        app.worktrees.clear();
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::Sessions);
        assert_eq!(app.popup_state.session_list.selected(), Some(0));
    }

    #[test]
    fn test_cross_section_prev_issues_to_branch_input_no_worktrees_no_sessions() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.sessions.clear();
        app.worktrees.clear();
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        app.cross_section_prev();

        assert_eq!(app.popup_state.section, PopupSection::BranchInput);
    }

    #[test]
    fn test_handle_enter_for_section_issues() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(0));

        let action = app.handle_enter_for_section();

        assert_eq!(action, Some(AppAction::SelectIssue { number: 1 }));
    }

    #[test]
    fn test_handle_enter_for_section_issues_no_selection() {
        let (mut app, _rx) = create_test_app();
        app.popup_state.section = PopupSection::Issues;
        // No issues

        let action = app.handle_enter_for_section();

        assert_eq!(action, None);
    }

    #[test]
    fn test_workspace_popup_ctrl_m_confirm_in_issues() {
        let (mut app, _rx) = create_test_app_with_issues(2);
        app.state = AppState::WorkspacePopup;
        app.popup_state.section = PopupSection::Issues;
        app.popup_state.issue_list.select(Some(1));

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::SelectIssue { number: 2 }));
    }

    // === Phase 8: Additional Coverage Tests ===

    #[test]
    fn test_handle_key_issue_loading_esc() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_handle_key_issue_loading_unhandled() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::IssueLoading {
            issue_number: 42,
            phase: IssueLoadingPhase::FetchingIssue,
        };

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_action_select_popup_ctrl_m() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![ActionChoice {
            branch: "feat/issue-42".to_string(),
            action: ActionType::Implement,
            prompt: "Implement #42".to_string(),
        }];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };
        app.action_select_state.list_state.select(Some(0));

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectActionChoice { index: 0 }));
    }

    #[test]
    fn test_handle_key_action_select_popup_ctrl_m_no_selection() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_action_select_popup_unhandled_char() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_confirm_permissions_tab_toggle() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::TogglePermissionsChoice));
    }

    #[test]
    fn test_handle_key_confirm_permissions_left_toggle() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        let key = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::TogglePermissionsChoice));
    }

    #[test]
    fn test_handle_key_confirm_permissions_right_toggle() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::TogglePermissionsChoice));
    }

    #[test]
    fn test_handle_key_confirm_permissions_unhandled_char() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, None);
    }

    #[test]
    fn test_handle_key_action_select_popup_up_arrow() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectPrev));
    }

    #[test]
    fn test_handle_key_action_select_popup_down_arrow() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectNext));
    }

    #[test]
    fn test_handle_key_action_select_popup_vim_j() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectNext));
    }

    #[test]
    fn test_handle_key_action_select_popup_vim_k() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectPrev));
    }

    #[test]
    fn test_handle_key_action_select_popup_emacs_ctrl_n() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectNext));
    }

    #[test]
    fn test_handle_key_action_select_popup_emacs_ctrl_p() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices: vec![],
        };

        let key = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectPrev));
    }

    #[test]
    fn test_handle_key_action_select_enter_with_selection() {
        use crate::github::{ActionChoice, ActionType};

        let (mut app, _rx) = create_test_app();
        let choices = vec![
            ActionChoice {
                branch: "feat/issue-1".to_string(),
                action: ActionType::Implement,
                prompt: "First".to_string(),
            },
            ActionChoice {
                branch: "feat/issue-2".to_string(),
                action: ActionType::Survey,
                prompt: "Second".to_string(),
            },
        ];
        app.state = AppState::ActionSelectPopup {
            issue_number: 42,
            choices,
        };
        app.action_select_state.list_state.select(Some(1));

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::SelectActionChoice { index: 1 }));
    }

    #[test]
    fn test_confirm_permissions_ctrl_enter_when_yes() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::ConfirmDangerousPermissions));
    }

    #[test]
    fn test_confirm_permissions_ctrl_enter_when_no() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: false,
        };

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL);
        let action = app.handle_key(key);
        assert_eq!(action, Some(AppAction::CancelIssueFlow));
    }

    #[test]
    fn test_confirm_permissions_plain_enter_unhandled() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::ConfirmPermissions {
            branch: "feat/test".to_string(),
            prompt: "Test".to_string(),
            selected_yes: true,
        };

        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let action = app.handle_key(key);
        // Plain Enter without Ctrl is unhandled
        assert_eq!(action, None);
    }
}
