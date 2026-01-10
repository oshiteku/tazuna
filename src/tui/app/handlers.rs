//! Session lifecycle and event handling for TUI application.
//!
//! Contains session management methods and `SessionEvent` handlers.

use std::path::Path;

use crate::error::SessionError;
use crate::notification::TerminalBell;
use crate::session::{SessionCommand, SessionEvent, SessionId, SessionStatus};
use crate::tui::popup::{ActionSelectPopupState, IssueItem, WorktreeItem, WorktreeLoadingState};

use super::state::{AppState, IssueLoadingPhase, PreviousState, SessionSnapshot};
use super::tuiapp::TuiApp;

impl TuiApp {
    /// Resize terminal and forward to PTY processes
    pub(super) async fn resize_terminal(&mut self, rows: u16, cols: u16) {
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

    /// Transition to error popup state
    pub(super) fn show_error(&mut self, message: String) {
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
    pub(super) async fn create_session_with_branch(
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
    pub(super) async fn adopt_worktree(&mut self, path: &Path) -> Result<(), SessionError> {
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
    pub(super) async fn close_session(&mut self, id: SessionId) {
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
    pub(super) async fn refresh_worktrees(&mut self) {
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

    pub(super) async fn terminate_current_session(&mut self) -> Result<(), SessionError> {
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

    pub(super) fn switch_session(&mut self, idx: usize) {
        if idx < self.sessions.len() {
            self.active_idx = idx;
        }
    }

    pub(super) fn next_session(&mut self) {
        if !self.sessions.is_empty() {
            self.active_idx = (self.active_idx + 1) % self.sessions.len();
        }
    }

    pub(super) fn prev_session(&mut self) {
        if !self.sessions.is_empty() {
            self.active_idx = if self.active_idx == 0 {
                self.sessions.len() - 1
            } else {
                self.active_idx - 1
            };
        }
    }

    pub(super) async fn send_input(&mut self, data: &[u8]) {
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

    pub(super) fn scroll(&mut self, delta: i32) {
        if let Some(session) = self.sessions.get(self.active_idx) {
            let offset = self.scroll_offsets.entry(session.id).or_insert(0);
            if delta < 0 {
                *offset = offset.saturating_add(delta.unsigned_abs() as usize);
            } else {
                *offset = offset.saturating_sub(delta.unsigned_abs() as usize);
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
    pub(super) async fn process_pending_auto_input(&mut self) {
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
}
