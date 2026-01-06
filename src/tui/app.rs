//! TUI application state and event loop.
//!
//! Manages application state machine, handles input, and renders UI.

use std::collections::HashMap;
use std::io::Stdout;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout},
    widgets::ListState,
};
use tokio::sync::mpsc;

use crate::error::SessionError;
use crate::session::{SessionCommand, SessionEvent, SessionId, SessionStatus};
use crate::tui::popup::{ConfirmQuitPopup, SessionItem, SessionListPopup, centered_rect};
use crate::tui::status_bar::StatusBar;
use crate::tui::tabs::{StatusIndicator, TabBar, TabItem};
use crate::tui::terminal::TerminalView;

/// Approximate tab width for mouse click detection
const TAB_WIDTH: u16 = 15;

/// Application state machine
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppState {
    /// Normal mode - terminal view with tab bar
    #[default]
    Normal,
    /// Session list popup displayed
    SessionList,
    /// Confirm quit popup displayed
    ConfirmQuit,
}

/// Actions that can be dispatched by input handling
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAction {
    /// Create new session
    CreateSession,
    /// Terminate current session
    TerminateCurrentSession,
    /// Switch to session by index
    SwitchSession(usize),
    /// Switch to next session
    NextSession,
    /// Switch to previous session
    PrevSession,
    /// Show session list popup
    ShowSessionList,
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
    /// Confirm selection in popup
    ConfirmSelection,
    /// Toggle quit selection
    ToggleQuitSelection,
    /// Quit application
    Quit,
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
}

/// TUI application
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
    /// Session list popup state
    list_state: ListState,
    /// Confirm quit popup state
    quit_selected_yes: bool,
    /// Notification count (placeholder for hooks integration)
    notifications: usize,
    /// Scroll offset per session
    scroll_offsets: HashMap<SessionId, usize>,
    /// Should quit flag
    should_quit: bool,
}

impl TuiApp {
    /// Create new TUI application
    #[must_use]
    pub fn new(cmd_tx: mpsc::Sender<SessionCommand>, max_sessions: usize) -> Self {
        Self {
            state: AppState::Normal,
            sessions: Vec::new(),
            active_idx: 0,
            terminal_buffers: HashMap::new(),
            cmd_tx,
            size: (24, 80),
            max_sessions,
            list_state: ListState::default(),
            quit_selected_yes: false,
            notifications: 0,
            scroll_offsets: HashMap::new(),
            should_quit: false,
        }
    }

    /// Get current application state
    #[must_use]
    pub fn state(&self) -> AppState {
        self.state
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
            AppState::SessionList => self.handle_key_session_list(key),
            AppState::ConfirmQuit => self.handle_key_confirm_quit(key),
        }
    }

    #[allow(clippy::unused_self)]
    fn handle_key_normal(&mut self, key: KeyEvent) -> Option<AppAction> {
        // Check for Ctrl modifiers first
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('t') => Some(AppAction::CreateSession),
                KeyCode::Char('w') => Some(AppAction::TerminateCurrentSession),
                KeyCode::Char('n') => Some(AppAction::NextSession),
                KeyCode::Char('p') => Some(AppAction::PrevSession),
                KeyCode::Char('s') => Some(AppAction::ShowSessionList),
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

    #[allow(clippy::unused_self)]
    fn handle_key_session_list(&mut self, key: KeyEvent) -> Option<AppAction> {
        match key.code {
            KeyCode::Esc => Some(AppAction::HidePopup),
            KeyCode::Enter => Some(AppAction::ConfirmSelection),
            KeyCode::Char('j') | KeyCode::Down => Some(AppAction::SelectNext),
            KeyCode::Char('k') | KeyCode::Up => Some(AppAction::SelectPrev),
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(AppAction::ShowConfirmQuit)
            }
            _ => None,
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
    pub async fn dispatch(&mut self, action: AppAction) -> Result<(), SessionError> {
        match action {
            AppAction::CreateSession => {
                self.create_session().await?;
            }
            AppAction::TerminateCurrentSession => {
                self.terminate_current_session().await?;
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
            AppAction::ShowSessionList => {
                self.state = AppState::SessionList;
                self.list_state.select(Some(self.active_idx));
            }
            AppAction::HidePopup => {
                self.state = AppState::Normal;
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
                if let Some(idx) = self.list_state.selected() {
                    self.switch_session(idx);
                    self.state = AppState::Normal;
                }
            }
            AppAction::ToggleQuitSelection => {
                self.quit_selected_yes = !self.quit_selected_yes;
            }
        }
        Ok(())
    }

    async fn create_session(&mut self) -> Result<(), SessionError> {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();
        self.cmd_tx
            .send(SessionCommand::Create {
                cmd: "claude".to_string(),
                args: vec![],
                cwd: None,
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

        // Wait for response (non-blocking in real usage)
        if let Ok(result) = response_rx.await {
            result?;
        }
        Ok(())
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
        if self.sessions.is_empty() {
            return;
        }
        let current = self.list_state.selected().unwrap_or(0);
        let next = (current + 1) % self.sessions.len();
        self.list_state.select(Some(next));
    }

    fn select_prev(&mut self) {
        if self.sessions.is_empty() {
            return;
        }
        let current = self.list_state.selected().unwrap_or(0);
        let prev = if current == 0 {
            self.sessions.len() - 1
        } else {
            current - 1
        };
        self.list_state.select(Some(prev));
    }

    /// Handle session event from manager
    pub fn handle_session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Created { id } => {
                // Create new session snapshot
                let name = format!("session-{}", self.sessions.len() + 1);
                self.sessions.push(SessionSnapshot {
                    id,
                    name,
                    status: SessionStatus::Running,
                });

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
            }
            SessionEvent::Error { id, error } => {
                // Log error (could add notification here)
                tracing::error!("Session {id} error: {error}");
            }
        }
    }

    /// Render UI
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
        let active_name = self.sessions.get(self.active_idx).map(|s| s.name.as_str());
        let mut status_bar = StatusBar::new(self.sessions.len(), self.max_sessions)
            .notifications(self.notifications);
        if let Some(name) = active_name {
            status_bar = status_bar.active_session(name);
        }
        frame.render_widget(status_bar, chunks[2]);

        // Render popup overlay if needed
        match self.state {
            AppState::SessionList => {
                let popup_area = centered_rect(60, 50, area);
                let items: Vec<SessionItem> = self
                    .sessions
                    .iter()
                    .map(|s| SessionItem::new(&s.name, StatusIndicator::from(&s.status)))
                    .collect();
                let popup = SessionListPopup::new(&items);
                frame.render_stateful_widget(popup, popup_area, &mut self.list_state);
            }
            AppState::ConfirmQuit => {
                let popup_area = centered_rect(40, 20, area);
                let mut popup = ConfirmQuitPopup::new();
                if self.quit_selected_yes {
                    popup = popup.select_yes();
                }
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

            // Poll for crossterm events
            if poll(Duration::from_millis(16))? {
                let event = read()?;
                if let Some(action) = self.handle_event(&event) {
                    self.dispatch(action).await?;
                }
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
    use tokio::sync::mpsc;

    fn create_test_app() -> (TuiApp, mpsc::Receiver<SessionCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::channel(16);
        let app = TuiApp::new(cmd_tx, 10);
        (app, cmd_rx)
    }

    #[test]
    fn test_initial_state_normal() {
        let (app, _rx) = create_test_app();
        assert_eq!(app.state(), AppState::Normal);
    }

    #[test]
    fn test_ctrl_s_shows_session_list() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::ShowSessionList));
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
        app.state = AppState::SessionList;

        let key = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::HidePopup));
    }

    #[test]
    fn test_ctrl_t_creates_session() {
        let (mut app, _rx) = create_test_app();
        let key = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        let action = app.handle_key(key);

        assert_eq!(action, Some(AppAction::CreateSession));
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

        app.handle_session_event(SessionEvent::Created { id });

        assert_eq!(app.sessions.len(), 1);
        assert_eq!(app.sessions[0].id, id);
        assert!(app.terminal_buffers.contains_key(&id));
    }

    #[test]
    fn test_session_output_event() {
        let (mut app, _rx) = create_test_app();
        let id = SessionId::new_v4();

        // Create session first
        app.handle_session_event(SessionEvent::Created { id });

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

        app.handle_session_event(SessionEvent::Created { id });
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

        app.handle_session_event(SessionEvent::Created { id });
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
        app.handle_session_event(SessionEvent::Created { id });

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
    fn test_session_list_navigation() {
        let (mut app, _rx) = create_test_app();

        for _ in 0..3 {
            app.handle_session_event(SessionEvent::Created {
                id: SessionId::new_v4(),
            });
        }

        app.state = AppState::SessionList;
        app.list_state.select(Some(0));

        // Select next
        app.select_next();
        assert_eq!(app.list_state.selected(), Some(1));

        // Select prev
        app.select_prev();
        assert_eq!(app.list_state.selected(), Some(0));

        // Wrap around
        app.select_prev();
        assert_eq!(app.list_state.selected(), Some(2));
    }

    #[tokio::test]
    async fn test_dispatch_hide_popup() {
        let (mut app, _rx) = create_test_app();
        app.state = AppState::SessionList;

        app.dispatch(AppAction::HidePopup).await.unwrap();
        assert_eq!(app.state, AppState::Normal);
    }

    #[tokio::test]
    async fn test_dispatch_show_session_list() {
        let (mut app, _rx) = create_test_app();

        app.dispatch(AppAction::ShowSessionList).await.unwrap();
        assert_eq!(app.state, AppState::SessionList);
    }

    #[tokio::test]
    async fn test_dispatch_confirm_quit() {
        let (mut app, _rx) = create_test_app();

        app.dispatch(AppAction::ConfirmQuit).await.unwrap();
        assert!(app.should_quit());
    }
}
