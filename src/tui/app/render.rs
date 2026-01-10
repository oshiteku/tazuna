//! TUI rendering for TUI application.
//!
//! Contains render method for drawing UI components.

use ratatui::{
    Frame,
    layout::{Constraint, Layout},
};

use crate::tui::popup::{
    ActionSelectPopup, ConfirmPermissionsPopup, ConfirmQuitPopup, ErrorPopup, IssueItem,
    SessionItem, SessionTerminatedPopup, WorkspacePopup, centered_rect,
};
use crate::tui::status_bar::StatusBar;
use crate::tui::tabs::{StatusIndicator, TabBar, TabItem};
use crate::tui::terminal::TerminalView;

use super::state::AppState;
use super::tuiapp::TuiApp;

impl TuiApp {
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
                ref phase,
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
}
