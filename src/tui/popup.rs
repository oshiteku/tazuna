//! Popup widgets for TUI.
//!
//! Provides session list popup, workspace popup, and notification popups.

use std::path::PathBuf;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, StatefulWidget, Widget},
};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse};

use crate::github::{ActionChoice, ActionType};
use crate::tui::tabs::StatusIndicator;
use crate::worktree::GitWorktreeStatus;

/// Loading state for async worktree operations
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WorktreeLoadingState {
    /// No operation in progress
    #[default]
    Idle,
    /// Fetching from remotes
    Fetching,
    /// Pulling changes for specific worktree
    Pulling { path: PathBuf },
    /// Deleting a worktree
    Deleting { path: PathBuf },
    /// Fetching GitHub issues
    FetchingIssues,
    /// Generating action choices for an issue
    GeneratingActions { issue_number: u32 },
}

/// Section focus within combined workspace popup
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupSection {
    /// Branch name input field
    #[default]
    BranchInput,
    /// Active sessions list
    Sessions,
    /// Available worktrees list
    Worktrees,
    /// GitHub issues list
    Issues,
}

impl PopupSection {
    /// Move to next section
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::BranchInput => Self::Sessions,
            Self::Sessions => Self::Worktrees,
            Self::Worktrees => Self::Issues,
            Self::Issues => Self::BranchInput,
        }
    }

    /// Move to previous section
    #[must_use]
    pub fn prev(self) -> Self {
        match self {
            Self::BranchInput => Self::Issues,
            Self::Sessions => Self::BranchInput,
            Self::Worktrees => Self::Sessions,
            Self::Issues => Self::Worktrees,
        }
    }
}

/// Worktree item for popup display
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeItem {
    /// Display name (directory name from path)
    pub display_name: String,
    /// Branch name
    pub branch: String,
    /// Full path to worktree
    pub path: PathBuf,
    /// Git status (dirty, ahead/behind, etc.)
    pub status: GitWorktreeStatus,
}

impl WorktreeItem {
    /// Create new worktree item from path and branch
    #[must_use]
    pub fn new(branch: impl Into<String>, path: PathBuf, status: GitWorktreeStatus) -> Self {
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();
        Self {
            display_name,
            branch: branch.into(),
            path,
            status,
        }
    }

    /// Format git status as display string (ohmyzsh/magit style)
    ///
    /// Format: `[*↑3↓2]` or `[⊘]` for detached or `[?]` for no upstream
    fn status_display(&self) -> Option<String> {
        let s = &self.status;

        if s.detached {
            return Some("⊘".to_string());
        }

        if s.no_upstream {
            return Some("?".to_string());
        }

        let mut parts = Vec::new();
        if s.dirty {
            parts.push("*".to_string());
        }
        if s.ahead > 0 {
            parts.push(format!("↑{}", s.ahead));
        }
        if s.behind > 0 {
            parts.push(format!("↓{}", s.behind));
        }

        if parts.is_empty() {
            None // Clean state - no indicator
        } else {
            Some(parts.join(""))
        }
    }

    /// Get color based on status
    fn status_color(&self) -> Color {
        let s = &self.status;
        if s.dirty {
            Color::Yellow
        } else if s.behind > 0 {
            Color::Red
        } else if s.ahead > 0 {
            Color::Cyan
        } else {
            Color::Green
        }
    }
}

/// Issue item for popup display
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueItem {
    /// Issue number
    pub number: u32,
    /// Issue title
    pub title: String,
    /// Labels (comma-separated for display)
    pub labels: String,
}

impl IssueItem {
    /// Create new issue item
    #[must_use]
    pub fn new(number: u32, title: impl Into<String>, labels: impl Into<String>) -> Self {
        Self {
            number,
            title: title.into(),
            labels: labels.into(),
        }
    }
}

/// Combined workspace popup state
#[derive(Debug, Default)]
pub struct WorkspacePopupState {
    /// Current focus section
    pub section: PopupSection,
    /// Branch input buffer
    pub input: String,
    /// Cursor position in input
    pub cursor: usize,
    /// Session list selection
    pub session_list: ListState,
    /// Worktree list selection
    pub worktree_list: ListState,
    /// Issue list selection
    pub issue_list: ListState,
    /// Loading state for async operations
    pub loading: WorktreeLoadingState,
    /// Spinner animation state
    pub throbber_state: ThrobberState,
}

impl WorkspacePopupState {
    /// Create new workspace popup state
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Move to next section
    pub fn next_section(&mut self) {
        self.section = self.section.next();
    }

    /// Move to previous section
    pub fn prev_section(&mut self) {
        self.section = self.section.prev();
    }

    /// Insert character at cursor position
    pub fn input_char(&mut self, c: char) {
        self.input.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    /// Delete character before cursor (backspace)
    pub fn input_backspace(&mut self) {
        if self.cursor > 0 {
            let prev_char_boundary = self
                .input
                .char_indices()
                .take_while(|(i, _)| *i < self.cursor)
                .last()
                .map_or(0, |(i, _)| i);
            self.input.remove(prev_char_boundary);
            self.cursor = prev_char_boundary;
        }
    }

    /// Move cursor left
    pub fn cursor_left(&mut self) {
        if self.cursor > 0 {
            self.cursor = self
                .input
                .char_indices()
                .take_while(|(i, _)| *i < self.cursor)
                .last()
                .map_or(0, |(i, _)| i);
        }
    }

    /// Move cursor right
    pub fn cursor_right(&mut self) {
        if self.cursor < self.input.len() {
            self.cursor = self
                .input
                .char_indices()
                .find(|(i, _)| *i > self.cursor)
                .map_or(self.input.len(), |(i, _)| i);
        }
    }

    /// Clear input and reset cursor
    pub fn clear_input(&mut self) {
        self.input.clear();
        self.cursor = 0;
    }

    /// Advance spinner animation (call on each frame when loading)
    pub fn tick_spinner(&mut self) {
        if self.loading != WorktreeLoadingState::Idle {
            self.throbber_state.calc_next();
        }
    }

    /// Check if loading operation is in progress
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading != WorktreeLoadingState::Idle
    }

    /// Get loading message for spinner
    #[must_use]
    pub fn loading_message(&self) -> &'static str {
        match &self.loading {
            WorktreeLoadingState::Idle => "",
            WorktreeLoadingState::Fetching => "Fetching...",
            WorktreeLoadingState::Pulling { .. } => "Pulling...",
            WorktreeLoadingState::Deleting { .. } => "Deleting...",
            WorktreeLoadingState::FetchingIssues => "Loading issues...",
            WorktreeLoadingState::GeneratingActions { .. } => "Generating actions...",
        }
    }
}

/// Calculate centered rectangle
#[must_use]
pub fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let width = r.width * percent_x / 100;
    let height = r.height * percent_y / 100;
    let x = r.x + (r.width.saturating_sub(width)) / 2;
    let y = r.y + (r.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width, height)
}

/// Session item for popup list
#[derive(Debug, Clone)]
pub struct SessionItem {
    /// Session name
    pub name: String,
    /// Status indicator
    pub status: StatusIndicator,
    /// Branch name (if associated with a worktree)
    pub branch: Option<String>,
}

impl SessionItem {
    /// Create new session item
    #[must_use]
    pub fn new(name: impl Into<String>, status: StatusIndicator) -> Self {
        Self {
            name: name.into(),
            status,
            branch: None,
        }
    }

    /// Set branch name
    #[must_use]
    pub fn branch(mut self, branch: Option<String>) -> Self {
        self.branch = branch;
        self
    }
}

/// Session list popup widget
pub struct SessionListPopup<'a> {
    /// Session items
    sessions: &'a [SessionItem],
    /// Block title
    title: &'a str,
}

impl<'a> SessionListPopup<'a> {
    /// Create new session list popup
    #[must_use]
    pub fn new(sessions: &'a [SessionItem]) -> Self {
        Self {
            sessions,
            title: "Sessions (Enter: select, Esc: close)",
        }
    }

    /// Set popup title
    #[must_use]
    pub fn title(mut self, title: &'a str) -> Self {
        self.title = title;
        self
    }
}

impl StatefulWidget for SessionListPopup<'_> {
    type State = ListState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        // Clear background
        Clear.render(area, buf);

        // Create list items
        let items: Vec<ListItem> = self
            .sessions
            .iter()
            .map(|session| {
                let indicator = Span::styled(
                    format!("{} ", session.status.symbol()),
                    Style::default().fg(session.status.color()),
                );
                let name = Span::raw(&session.name);
                ListItem::new(Line::from(vec![indicator, name]))
            })
            .collect();

        let list = List::new(items)
            .block(
                Block::default()
                    .title(self.title)
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan)),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        StatefulWidget::render(list, area, buf, state);
    }
}

/// Confirm quit popup widget
pub struct ConfirmQuitPopup {
    /// Selected option (false = No, true = Yes)
    pub selected_yes: bool,
}

impl ConfirmQuitPopup {
    /// Create new confirm quit popup
    #[must_use]
    pub fn new() -> Self {
        Self {
            selected_yes: false,
        }
    }

    /// Set selected to Yes
    #[must_use]
    pub fn select_yes(mut self) -> Self {
        self.selected_yes = true;
        self
    }

    /// Set selected to No
    #[must_use]
    pub fn select_no(mut self) -> Self {
        self.selected_yes = false;
        self
    }
}

impl Default for ConfirmQuitPopup {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for ConfirmQuitPopup {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = Block::default()
            .title("Quit jinba?")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow));

        let inner = block.inner(area);
        block.render(area, buf);

        // Message
        let msg = Line::from("All sessions will be terminated.");
        buf.set_line(inner.x + 1, inner.y, &msg, inner.width.saturating_sub(2));

        // Options
        let yes_style = if self.selected_yes {
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        let no_style = if self.selected_yes {
            Style::default().fg(Color::Gray)
        } else {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        };

        let options = Line::from(vec![
            Span::raw("  "),
            Span::styled("[Y]es", yes_style),
            Span::raw("   "),
            Span::styled("[N]o", no_style),
        ]);

        if inner.height > 2 {
            buf.set_line(inner.x, inner.y + 2, &options, inner.width);
        }
    }
}

/// Error popup widget
pub struct ErrorPopup<'a> {
    /// Error message to display
    message: &'a str,
}

impl<'a> ErrorPopup<'a> {
    /// Create new error popup
    #[must_use]
    pub fn new(message: &'a str) -> Self {
        Self { message }
    }
}

impl Widget for ErrorPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = Block::default()
            .title(" Error ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Red));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height > 0 && inner.width > 2 {
            // Wrap message to fit within popup
            let max_width = inner.width.saturating_sub(2) as usize;
            let max_lines = inner.height.saturating_sub(2) as usize;

            // Simple character-based line wrapping
            let mut lines: Vec<String> = Vec::new();
            let mut current_line = String::new();
            let mut char_count = 0;

            for ch in self.message.chars() {
                if char_count >= max_width {
                    lines.push(current_line);
                    current_line = String::new();
                    char_count = 0;
                    if lines.len() >= max_lines {
                        break;
                    }
                }
                current_line.push(ch);
                char_count += 1;
            }
            if !current_line.is_empty() && lines.len() < max_lines {
                lines.push(current_line);
            }

            // Render message lines
            #[allow(clippy::cast_possible_truncation)]
            for (i, line_text) in lines.iter().enumerate() {
                let line = Line::from(Span::styled(
                    line_text.as_str(),
                    Style::default().fg(Color::White),
                ));
                buf.set_line(inner.x + 1, inner.y + i as u16, &line, max_width as u16);
            }

            // Render hint at bottom
            if inner.height > 2 {
                let hint = Line::from(Span::styled(
                    "[Enter/Esc] OK",
                    Style::default().fg(Color::Gray),
                ));
                let hint_y = inner.y + inner.height.saturating_sub(1);
                buf.set_line(inner.x + 1, hint_y, &hint, inner.width.saturating_sub(2));
            }
        }
    }
}

/// Session terminated popup widget
pub struct SessionTerminatedPopup<'a> {
    /// Session name
    session_name: &'a str,
    /// Exit code if available
    exit_code: Option<i32>,
}

impl<'a> SessionTerminatedPopup<'a> {
    /// Create new session terminated popup
    #[must_use]
    pub fn new(session_name: &'a str, exit_code: Option<i32>) -> Self {
        Self {
            session_name,
            exit_code,
        }
    }
}

impl Widget for SessionTerminatedPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = Block::default()
            .title(" Session Terminated ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height > 0 && inner.width > 2 {
            // Session name
            let name_line = Line::from(vec![
                Span::styled("Session: ", Style::default().fg(Color::Gray)),
                Span::styled(self.session_name, Style::default().fg(Color::White)),
            ]);
            buf.set_line(
                inner.x + 1,
                inner.y + 1,
                &name_line,
                inner.width.saturating_sub(2),
            );

            // Exit code
            let exit_text = match self.exit_code {
                Some(code) => format!("Exit code: {code}"),
                None => "Exit code: unknown".to_string(),
            };
            let exit_line = Line::from(Span::styled(exit_text, Style::default().fg(Color::Gray)));
            buf.set_line(
                inner.x + 1,
                inner.y + 2,
                &exit_line,
                inner.width.saturating_sub(2),
            );

            // Hint
            if inner.height > 4 {
                let hint = Line::from(Span::styled(
                    "[C] Close session  [K] Keep",
                    Style::default().fg(Color::Cyan),
                ));
                let hint_y = inner.y + inner.height.saturating_sub(1);
                buf.set_line(inner.x + 1, hint_y, &hint, inner.width.saturating_sub(2));
            }
        }
    }
}

/// Combined workspace popup widget (sessions + worktrees + issues + branch input)
pub struct WorkspacePopup<'a> {
    /// Active sessions
    sessions: &'a [SessionItem],
    /// Available worktrees
    worktrees: &'a [WorktreeItem],
    /// GitHub issues
    issues: &'a [IssueItem],
    /// Branch name input
    input: &'a str,
    /// Cursor position in input
    cursor: usize,
    /// Current focused section
    section: PopupSection,
}

impl<'a> WorkspacePopup<'a> {
    /// Create new workspace popup
    #[must_use]
    pub fn new(
        sessions: &'a [SessionItem],
        worktrees: &'a [WorktreeItem],
        issues: &'a [IssueItem],
        input: &'a str,
        cursor: usize,
        section: PopupSection,
    ) -> Self {
        Self {
            sessions,
            worktrees,
            issues,
            input,
            cursor,
            section,
        }
    }

    fn render_input_section(&self, area: Rect, buf: &mut Buffer) {
        let is_focused = matches!(self.section, PopupSection::BranchInput);
        let border_color = if is_focused { Color::Cyan } else { Color::Gray };

        let block = Block::default()
            .title("New Branch (Enter: create)")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height > 0 && inner.width > 2 {
            // Render input text
            let input_style = if is_focused {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(Color::Gray)
            };
            let line = Line::from(Span::styled(self.input, input_style));
            buf.set_line(inner.x + 1, inner.y, &line, inner.width.saturating_sub(2));

            // Render cursor if focused
            if is_focused && inner.width > 1 {
                #[allow(clippy::cast_possible_truncation)]
                let cursor_offset = self.cursor as u16;
                let cursor_x = inner.x + 1 + cursor_offset;
                if cursor_x < inner.x + inner.width.saturating_sub(1) {
                    buf[(cursor_x, inner.y)]
                        .set_style(Style::default().bg(Color::White).fg(Color::Black));
                }
            }
        }
    }

    fn render_sessions_section(&self, area: Rect, buf: &mut Buffer, state: &mut ListState) {
        let is_focused = matches!(self.section, PopupSection::Sessions);
        let border_color = if is_focused { Color::Cyan } else { Color::Gray };

        let items: Vec<ListItem> = self
            .sessions
            .iter()
            .map(|session| {
                let indicator = Span::styled(
                    format!("{} ", session.status.symbol()),
                    Style::default().fg(session.status.color()),
                );
                let name = Span::raw(&session.name);
                let mut spans = vec![indicator, name];
                if let Some(branch) = &session.branch {
                    spans.push(Span::styled(
                        format!(" ({branch})"),
                        Style::default().fg(Color::Gray),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();

        let list = List::new(items)
            .block(
                Block::default()
                    .title("Sessions (Enter: switch, d: close)")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(border_color)),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        StatefulWidget::render(list, area, buf, state);
    }

    fn render_worktrees_section(&self, area: Rect, buf: &mut Buffer, state: &mut ListState) {
        let is_focused = matches!(self.section, PopupSection::Worktrees);
        let border_color = if is_focused { Color::Cyan } else { Color::Gray };

        let items: Vec<ListItem> = self
            .worktrees
            .iter()
            .map(|wt| {
                // Status-based indicator color
                let indicator_color = wt.status_color();
                let indicator = Span::styled("◆ ", Style::default().fg(indicator_color));

                let display_name = Span::styled(
                    &wt.display_name[..8.min(wt.display_name.len())],
                    Style::default().fg(Color::Yellow),
                );
                let branch = Span::styled(
                    format!(" ({})", wt.branch),
                    Style::default().fg(Color::Gray),
                );

                // Add status indicator: [*↑3↓2] or [⊘] or [?]
                let mut spans = vec![indicator, display_name, branch];
                if let Some(status_str) = wt.status_display() {
                    spans.push(Span::styled(
                        format!(" [{status_str}]"),
                        Style::default().fg(indicator_color),
                    ));
                }

                ListItem::new(Line::from(spans))
            })
            .collect();

        let list = List::new(items)
            .block(
                Block::default()
                    .title("Worktrees (Enter: adopt, d: delete, p: pull)")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(border_color)),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        StatefulWidget::render(list, area, buf, state);
    }

    fn render_issues_section(&self, area: Rect, buf: &mut Buffer, state: &mut ListState) {
        let is_focused = matches!(self.section, PopupSection::Issues);
        let border_color = if is_focused { Color::Cyan } else { Color::Gray };

        let items: Vec<ListItem> = self
            .issues
            .iter()
            .map(|issue| {
                let number = Span::styled(
                    format!("#{} ", issue.number),
                    Style::default().fg(Color::Yellow),
                );
                let title = Span::raw(&issue.title);
                let mut spans = vec![number, title];
                if !issue.labels.is_empty() {
                    spans.push(Span::styled(
                        format!(" [{}]", issue.labels),
                        Style::default().fg(Color::Magenta),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();

        let list = List::new(items)
            .block(
                Block::default()
                    .title("Issues (Enter: start work)")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(border_color)),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        StatefulWidget::render(list, area, buf, state);
    }
}

impl StatefulWidget for WorkspacePopup<'_> {
    type State = WorkspacePopupState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        use ratatui::layout::{Constraint, Direction, Layout};

        // Clear background
        Clear.render(area, buf);

        // Calculate layout: Input(3) | Sessions(30%) | Worktrees(25%) | Issues(25%) | Spinner(1 if loading)
        let has_spinner = state.is_loading();
        let constraints = if has_spinner {
            vec![
                Constraint::Length(3),      // Input
                Constraint::Percentage(30), // Sessions
                Constraint::Percentage(25), // Worktrees
                Constraint::Min(4),         // Issues
                Constraint::Length(1),      // Spinner
            ]
        } else {
            vec![
                Constraint::Length(3),      // Input
                Constraint::Percentage(30), // Sessions
                Constraint::Percentage(25), // Worktrees
                Constraint::Min(5),         // Issues
            ]
        };

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(area);

        self.render_input_section(chunks[0], buf);
        self.render_sessions_section(chunks[1], buf, &mut state.session_list);
        self.render_worktrees_section(chunks[2], buf, &mut state.worktree_list);
        self.render_issues_section(chunks[3], buf, &mut state.issue_list);

        // Render spinner if loading
        if has_spinner {
            let throbber = Throbber::default()
                .label(state.loading_message())
                .style(Style::default().fg(Color::Cyan))
                .throbber_style(Style::default().fg(Color::Yellow))
                .use_type(WhichUse::Spin);
            StatefulWidget::render(throbber, chunks[4], buf, &mut state.throbber_state);
        }
    }
}

/// State for action selection popup
#[derive(Debug, Default)]
pub struct ActionSelectPopupState {
    /// List selection state
    pub list_state: ListState,
}

impl ActionSelectPopupState {
    /// Create new action select popup state
    #[must_use]
    pub fn new() -> Self {
        let mut state = Self::default();
        state.list_state.select(Some(0));
        state
    }

    /// Select next item
    pub fn select_next(&mut self, len: usize) {
        if len == 0 {
            return;
        }
        let i = match self.list_state.selected() {
            Some(i) => (i + 1) % len,
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    /// Select previous item
    pub fn select_prev(&mut self, len: usize) {
        if len == 0 {
            return;
        }
        let i = match self.list_state.selected() {
            Some(i) => {
                if i == 0 {
                    len - 1
                } else {
                    i - 1
                }
            }
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    /// Get currently selected index
    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.list_state.selected()
    }
}

/// Action selection popup widget
///
/// Displays generated action choices for an issue.
pub struct ActionSelectPopup<'a> {
    /// Issue number for title
    issue_number: u32,
    /// Available action choices
    choices: &'a [ActionChoice],
}

impl<'a> ActionSelectPopup<'a> {
    /// Create new action select popup
    #[must_use]
    pub fn new(issue_number: u32, choices: &'a [ActionChoice]) -> Self {
        Self {
            issue_number,
            choices,
        }
    }

    /// Get action type color
    fn action_color(action: ActionType) -> Color {
        match action {
            ActionType::Implement => Color::Green,
            ActionType::Survey => Color::Cyan,
            ActionType::Bugfix => Color::Red,
            ActionType::Refactor => Color::Yellow,
            ActionType::Docs => Color::Magenta,
        }
    }

    /// Truncate string to max length with ellipsis
    fn truncate(s: &str, max_len: usize) -> String {
        if s.len() <= max_len {
            s.to_string()
        } else {
            format!("{}...", &s[..max_len.saturating_sub(3)])
        }
    }
}

impl StatefulWidget for ActionSelectPopup<'_> {
    type State = ActionSelectPopupState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        // Clear background
        Clear.render(area, buf);

        // Calculate available width for prompt (total - action(10) - branch(25) - separators(6))
        let prompt_width = area.width.saturating_sub(45) as usize;

        // Create list items: [icon] action | branch | prompt
        let items: Vec<ListItem> = self
            .choices
            .iter()
            .map(|choice| {
                let icon = Span::styled(
                    format!("[{}] ", choice.action.icon()),
                    Style::default().fg(Self::action_color(choice.action)),
                );
                let action = Span::styled(
                    format!("{:10}", choice.action.as_str()),
                    Style::default().fg(Self::action_color(choice.action)),
                );
                let branch = Span::styled(
                    format!("{:25}", Self::truncate(&choice.branch, 23)),
                    Style::default().fg(Color::Yellow),
                );
                let prompt = Span::styled(
                    Self::truncate(&choice.prompt, prompt_width),
                    Style::default().fg(Color::Gray),
                );
                ListItem::new(Line::from(vec![
                    icon,
                    action,
                    Span::raw(" "),
                    branch,
                    Span::raw(" "),
                    prompt,
                ]))
            })
            .collect();

        let title = format!(
            "Select Action for Issue #{} (Enter: select, Esc/Ctrl-g: cancel)",
            self.issue_number
        );

        let list = List::new(items)
            .block(
                Block::default()
                    .title(title)
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan)),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        StatefulWidget::render(list, area, buf, &mut state.list_state);
    }
}

/// Confirm dangerous permissions popup widget
///
/// Asks user to confirm using --dangerously-skip-permissions flag.
pub struct ConfirmPermissionsPopup<'a> {
    /// Branch name to be created
    branch: &'a str,
    /// Selected option (false = No, true = Yes)
    pub selected_yes: bool,
}

impl<'a> ConfirmPermissionsPopup<'a> {
    /// Create new confirm permissions popup
    #[must_use]
    pub fn new(branch: &'a str) -> Self {
        Self {
            branch,
            selected_yes: false,
        }
    }

    /// Set selected to Yes
    #[must_use]
    pub fn select_yes(mut self) -> Self {
        self.selected_yes = true;
        self
    }

    /// Set selected to No
    #[must_use]
    pub fn select_no(mut self) -> Self {
        self.selected_yes = false;
        self
    }
}

impl Widget for ConfirmPermissionsPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = Block::default()
            .title(" ⚠ Dangerous Permissions Mode ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height > 0 && inner.width > 2 {
            // Warning message
            let warning1 = Line::from(Span::styled(
                "This will start Claude Code with:",
                Style::default().fg(Color::White),
            ));
            buf.set_line(
                inner.x + 1,
                inner.y,
                &warning1,
                inner.width.saturating_sub(2),
            );

            let flag = Line::from(Span::styled(
                "--dangerously-skip-permissions",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ));
            buf.set_line(
                inner.x + 1,
                inner.y + 1,
                &flag,
                inner.width.saturating_sub(2),
            );

            // Branch info
            if inner.height > 3 {
                let branch_line = Line::from(vec![
                    Span::styled("Branch: ", Style::default().fg(Color::Gray)),
                    Span::styled(self.branch, Style::default().fg(Color::Yellow)),
                ]);
                buf.set_line(
                    inner.x + 1,
                    inner.y + 3,
                    &branch_line,
                    inner.width.saturating_sub(2),
                );
            }

            // Warning details
            if inner.height > 5 {
                let detail = Line::from(Span::styled(
                    "Claude can run any command without asking.",
                    Style::default().fg(Color::Gray),
                ));
                buf.set_line(
                    inner.x + 1,
                    inner.y + 5,
                    &detail,
                    inner.width.saturating_sub(2),
                );
            }

            // Options
            if inner.height > 7 {
                let yes_style = if self.selected_yes {
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Gray)
                };
                let no_style = if self.selected_yes {
                    Style::default().fg(Color::Gray)
                } else {
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                };

                let options = Line::from(vec![
                    Span::raw("  "),
                    Span::styled("[Y]es, I understand the risks", yes_style),
                    Span::raw("   "),
                    Span::styled("[N]o, cancel", no_style),
                ]);

                let options_y = inner.y + inner.height.saturating_sub(2);
                buf.set_line(inner.x, options_y, &options, inner.width);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_centered_rect() {
        let outer = Rect::new(0, 0, 100, 50);
        let inner = centered_rect(50, 40, outer);

        assert_eq!(inner.width, 50);
        assert_eq!(inner.height, 20);
        assert_eq!(inner.x, 25);
        assert_eq!(inner.y, 15);
    }

    #[test]
    fn test_centered_rect_small() {
        let outer = Rect::new(10, 10, 20, 10);
        let inner = centered_rect(50, 50, outer);

        assert_eq!(inner.width, 10);
        assert_eq!(inner.height, 5);
        assert_eq!(inner.x, 15);
        assert_eq!(inner.y, 12);
    }

    #[test]
    fn test_session_item_with_branch() {
        let item = SessionItem::new("my-session", StatusIndicator::Running)
            .branch(Some("feature/auth".to_string()));

        assert_eq!(item.name, "my-session");
        assert_eq!(item.branch, Some("feature/auth".to_string()));
    }

    #[test]
    fn test_session_item_without_branch() {
        let item = SessionItem::new("my-session", StatusIndicator::Running);

        assert_eq!(item.name, "my-session");
        assert_eq!(item.branch, None);
    }

    #[test]
    fn test_session_list_popup_renders() {
        let sessions = vec![
            SessionItem::new("session-1", StatusIndicator::Running),
            SessionItem::new("session-2", StatusIndicator::Terminated),
        ];
        let popup = SessionListPopup::new(&sessions);
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        let mut state = ListState::default();

        popup.render(area, &mut buf, &mut state);

        // Check that border and content appear
        let mut output = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                output.push_str(buf[(x, y)].symbol());
            }
            output.push('\n');
        }

        assert!(output.contains("session-1"));
        assert!(output.contains("session-2"));
    }

    #[test]
    fn test_session_list_popup_selection() {
        let sessions = vec![
            SessionItem::new("first", StatusIndicator::Running),
            SessionItem::new("second", StatusIndicator::Running),
        ];
        let popup = SessionListPopup::new(&sessions);
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        let mut state = ListState::default();
        state.select(Some(1));

        popup.render(area, &mut buf, &mut state);

        // Selection should be visible (highlight symbol "> ")
        let mut output = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                output.push_str(buf[(x, y)].symbol());
            }
            output.push('\n');
        }
        assert!(output.contains('>'));
    }

    #[test]
    fn test_confirm_quit_popup_default() {
        let popup = ConfirmQuitPopup::new();
        assert!(!popup.selected_yes);
    }

    #[test]
    fn test_confirm_quit_popup_renders() {
        let popup = ConfirmQuitPopup::new();
        let area = Rect::new(0, 0, 40, 6);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let mut output = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                output.push_str(buf[(x, y)].symbol());
            }
            output.push('\n');
        }

        assert!(output.contains("Quit"));
        assert!(output.contains("[Y]es"));
        assert!(output.contains("[N]o"));
    }

    // PopupSection tests
    #[test]
    fn popup_section_default_is_branch_input() {
        assert_eq!(PopupSection::default(), PopupSection::BranchInput);
    }

    #[test]
    fn popup_section_next_cycles() {
        assert_eq!(PopupSection::BranchInput.next(), PopupSection::Sessions);
        assert_eq!(PopupSection::Sessions.next(), PopupSection::Worktrees);
        assert_eq!(PopupSection::Worktrees.next(), PopupSection::Issues);
        assert_eq!(PopupSection::Issues.next(), PopupSection::BranchInput);
    }

    #[test]
    fn popup_section_prev_cycles() {
        assert_eq!(PopupSection::BranchInput.prev(), PopupSection::Issues);
        assert_eq!(PopupSection::Sessions.prev(), PopupSection::BranchInput);
        assert_eq!(PopupSection::Worktrees.prev(), PopupSection::Sessions);
        assert_eq!(PopupSection::Issues.prev(), PopupSection::Worktrees);
    }

    // WorktreeItem tests
    #[test]
    fn worktree_item_new() {
        let item = WorktreeItem::new(
            "jinba/abc123",
            PathBuf::from("/path/to/worktree"),
            GitWorktreeStatus::default(),
        );
        assert_eq!(item.display_name, "worktree");
        assert_eq!(item.branch, "jinba/abc123");
        assert_eq!(item.path, PathBuf::from("/path/to/worktree"));
        assert!(!item.status.dirty);
    }

    #[test]
    fn worktree_item_status_display_clean() {
        let item = WorktreeItem::new("main", PathBuf::from("/path"), GitWorktreeStatus::default());
        assert_eq!(item.status_display(), None);
    }

    #[test]
    fn worktree_item_status_display_dirty() {
        let item = WorktreeItem::new(
            "main",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                dirty: true,
                ..Default::default()
            },
        );
        assert_eq!(item.status_display(), Some("*".to_string()));
    }

    #[test]
    fn worktree_item_status_display_ahead_behind() {
        let item = WorktreeItem::new(
            "main",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                ahead: 3,
                behind: 2,
                ..Default::default()
            },
        );
        assert_eq!(item.status_display(), Some("↑3↓2".to_string()));
    }

    #[test]
    fn worktree_item_status_display_detached() {
        let item = WorktreeItem::new(
            "HEAD",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                detached: true,
                ..Default::default()
            },
        );
        assert_eq!(item.status_display(), Some("⊘".to_string()));
    }

    #[test]
    fn worktree_item_status_display_no_upstream() {
        let item = WorktreeItem::new(
            "main",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                no_upstream: true,
                ..Default::default()
            },
        );
        assert_eq!(item.status_display(), Some("?".to_string()));
    }

    // WorkspacePopupState tests
    #[test]
    fn workspace_popup_state_default() {
        let state = WorkspacePopupState::new();
        assert_eq!(state.section, PopupSection::BranchInput);
        assert!(state.input.is_empty());
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn workspace_popup_state_section_navigation() {
        let mut state = WorkspacePopupState::new();
        assert_eq!(state.section, PopupSection::BranchInput);

        state.next_section();
        assert_eq!(state.section, PopupSection::Sessions);

        state.next_section();
        assert_eq!(state.section, PopupSection::Worktrees);

        state.next_section();
        assert_eq!(state.section, PopupSection::Issues);

        state.next_section();
        assert_eq!(state.section, PopupSection::BranchInput);

        state.prev_section();
        assert_eq!(state.section, PopupSection::Issues);

        state.prev_section();
        assert_eq!(state.section, PopupSection::Worktrees);
    }

    #[test]
    fn workspace_popup_state_input_char() {
        let mut state = WorkspacePopupState::new();
        state.input_char('f');
        state.input_char('o');
        state.input_char('o');
        assert_eq!(state.input, "foo");
        assert_eq!(state.cursor, 3);
    }

    #[test]
    fn workspace_popup_state_input_backspace() {
        let mut state = WorkspacePopupState::new();
        state.input_char('a');
        state.input_char('b');
        state.input_char('c');
        assert_eq!(state.input, "abc");

        state.input_backspace();
        assert_eq!(state.input, "ab");
        assert_eq!(state.cursor, 2);

        state.input_backspace();
        assert_eq!(state.input, "a");
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn workspace_popup_state_input_backspace_empty() {
        let mut state = WorkspacePopupState::new();
        state.input_backspace(); // should not panic
        assert!(state.input.is_empty());
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn workspace_popup_state_cursor_movement() {
        let mut state = WorkspacePopupState::new();
        state.input_char('a');
        state.input_char('b');
        state.input_char('c');
        assert_eq!(state.cursor, 3);

        state.cursor_left();
        assert_eq!(state.cursor, 2);

        state.cursor_left();
        assert_eq!(state.cursor, 1);

        state.cursor_right();
        assert_eq!(state.cursor, 2);

        state.cursor_right();
        assert_eq!(state.cursor, 3);

        // At end, should stay
        state.cursor_right();
        assert_eq!(state.cursor, 3);

        // At start, should stay
        state.cursor = 0;
        state.cursor_left();
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn workspace_popup_state_clear_input() {
        let mut state = WorkspacePopupState::new();
        state.input_char('t');
        state.input_char('e');
        state.input_char('s');
        state.input_char('t');

        state.clear_input();
        assert!(state.input.is_empty());
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn workspace_popup_state_unicode_input() {
        let mut state = WorkspacePopupState::new();
        state.input_char('日');
        state.input_char('本');
        assert_eq!(state.input, "日本");
        assert_eq!(state.cursor, 6); // 3 bytes each

        state.input_backspace();
        assert_eq!(state.input, "日");
        assert_eq!(state.cursor, 3);
    }

    // WorkspacePopup tests
    #[test]
    fn workspace_popup_renders_empty() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::BranchInput);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("New Branch"));
        assert!(output.contains("Sessions"));
        assert!(output.contains("Worktrees"));
    }

    #[test]
    fn workspace_popup_renders_with_sessions() {
        let sessions = vec![
            SessionItem::new("session-1", StatusIndicator::Running),
            SessionItem::new("session-2", StatusIndicator::Terminated),
        ];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup = WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::Sessions);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("session-1"));
        assert!(output.contains("session-2"));
    }

    #[test]
    fn workspace_popup_renders_sessions_with_branches() {
        let sessions = vec![
            SessionItem::new("session-1", StatusIndicator::Running)
                .branch(Some("feature/test".to_string())),
            SessionItem::new("session-2", StatusIndicator::Terminated)
                .branch(Some("bugfix/issue".to_string())),
        ];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup = WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::Sessions);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("session-1"));
        assert!(output.contains("feature/test"));
        assert!(output.contains("session-2"));
        assert!(output.contains("bugfix/issue"));
    }

    #[test]
    fn workspace_popup_renders_with_worktrees() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees = vec![
            WorktreeItem::new(
                "jinba/abc123",
                PathBuf::from("/worktrees/abc12345"),
                GitWorktreeStatus {
                    dirty: true,
                    ..Default::default()
                },
            ),
            WorktreeItem::new(
                "feature/test",
                PathBuf::from("/worktrees/def67890"),
                GitWorktreeStatus {
                    ahead: 2,
                    behind: 1,
                    ..Default::default()
                },
            ),
        ];
        let popup = WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::Worktrees);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        // Display names from path
        assert!(output.contains("abc12345"));
        assert!(output.contains("def67890"));
        assert!(output.contains("jinba/abc123"));
        assert!(output.contains("feature/test"));
        // Status indicators
        assert!(output.contains("[*]")); // dirty
        assert!(output.contains("[↑2↓1]")); // ahead/behind
    }

    #[test]
    fn workspace_popup_renders_input_with_cursor() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup = WorkspacePopup::new(
            &sessions,
            &worktrees,
            &[],
            "feature/",
            8,
            PopupSection::BranchInput,
        );
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("feature/"));
    }

    #[test]
    fn workspace_popup_section_focus_changes_border() {
        let sessions = vec![SessionItem::new("test", StatusIndicator::Running)];
        let worktrees: Vec<WorktreeItem> = vec![];
        let area = Rect::new(0, 0, 60, 20);

        // BranchInput focused
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::BranchInput);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        popup.render(area, &mut buf, &mut state);

        // Sessions focused
        let popup = WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::Sessions);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        popup.render(area, &mut buf, &mut state);

        // Worktrees focused
        let popup = WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::Worktrees);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        popup.render(area, &mut buf, &mut state);

        // If we get here without panicking, the render works for all sections
    }

    /// Helper to convert buffer to string for assertions
    fn buffer_to_string(buf: &Buffer) -> String {
        let mut output = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                output.push_str(buf[(x, y)].symbol());
            }
            output.push('\n');
        }
        output
    }

    #[test]
    fn session_list_popup_title_builder() {
        let sessions = vec![SessionItem::new("test", StatusIndicator::Running)];
        let popup = SessionListPopup::new(&sessions).title("Custom Title");
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        let mut state = ListState::default();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Custom Title"));
    }

    #[test]
    fn confirm_quit_popup_select_yes() {
        let popup = ConfirmQuitPopup::new().select_yes();
        assert!(popup.selected_yes);
    }

    #[test]
    fn confirm_quit_popup_select_no() {
        let popup = ConfirmQuitPopup::new().select_yes().select_no();
        assert!(!popup.selected_yes);
    }

    #[test]
    fn confirm_quit_popup_default_impl() {
        let popup = ConfirmQuitPopup::default();
        assert!(!popup.selected_yes);
    }

    #[test]
    fn confirm_quit_popup_renders_yes_selected() {
        let popup = ConfirmQuitPopup::new().select_yes();
        let area = Rect::new(0, 0, 40, 6);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("[Y]es"));
        assert!(output.contains("[N]o"));
    }

    // === ErrorPopup tests ===

    #[test]
    fn error_popup_new() {
        let popup = ErrorPopup::new("test error");
        assert_eq!(popup.message, "test error");
    }

    #[test]
    fn error_popup_renders_message() {
        let popup = ErrorPopup::new("Something went wrong");
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Error"));
        assert!(output.contains("Something went wrong"));
        assert!(output.contains("[Enter/Esc] OK"));
    }

    #[test]
    fn error_popup_renders_small_area() {
        let popup = ErrorPopup::new("test");
        let area = Rect::new(0, 0, 20, 5);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Error"));
    }

    #[test]
    fn error_popup_renders_long_message() {
        let long_msg = "This is a very long error message that should be wrapped to fit within the popup boundaries";
        let popup = ErrorPopup::new(long_msg);
        let area = Rect::new(0, 0, 30, 10);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Error"));
    }

    // WorktreeLoadingState tests
    #[test]
    fn worktree_loading_state_default_is_idle() {
        assert_eq!(WorktreeLoadingState::default(), WorktreeLoadingState::Idle);
    }

    #[test]
    fn workspace_popup_state_is_loading() {
        let mut state = WorkspacePopupState::new();
        assert!(!state.is_loading());

        state.loading = WorktreeLoadingState::Fetching;
        assert!(state.is_loading());

        state.loading = WorktreeLoadingState::Pulling {
            path: PathBuf::from("/test"),
        };
        assert!(state.is_loading());

        state.loading = WorktreeLoadingState::Idle;
        assert!(!state.is_loading());
    }

    #[test]
    fn workspace_popup_state_loading_message() {
        let mut state = WorkspacePopupState::new();
        assert_eq!(state.loading_message(), "");

        state.loading = WorktreeLoadingState::Fetching;
        assert_eq!(state.loading_message(), "Fetching...");

        state.loading = WorktreeLoadingState::Pulling {
            path: PathBuf::from("/test"),
        };
        assert_eq!(state.loading_message(), "Pulling...");

        state.loading = WorktreeLoadingState::Deleting {
            path: PathBuf::from("/test"),
        };
        assert_eq!(state.loading_message(), "Deleting...");
    }

    #[test]
    fn workspace_popup_state_tick_spinner_when_loading() {
        let mut state = WorkspacePopupState::new();

        // When idle, tick should not change state
        state.tick_spinner();

        // When loading, tick should advance throbber
        state.loading = WorktreeLoadingState::Fetching;
        state.tick_spinner();
        // ThrobberState has internal state that advances
    }

    // WorktreeItem status_color tests
    #[test]
    fn worktree_item_status_color_dirty() {
        let item = WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                dirty: true,
                ..Default::default()
            },
        );
        assert_eq!(item.status_color(), Color::Yellow);
    }

    #[test]
    fn worktree_item_status_color_behind() {
        let item = WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                behind: 2,
                ..Default::default()
            },
        );
        assert_eq!(item.status_color(), Color::Red);
    }

    #[test]
    fn worktree_item_status_color_ahead() {
        let item = WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus {
                ahead: 1,
                ..Default::default()
            },
        );
        assert_eq!(item.status_color(), Color::Cyan);
    }

    #[test]
    fn worktree_item_status_color_clean() {
        let item = WorktreeItem::new(
            "branch",
            PathBuf::from("/path"),
            GitWorktreeStatus::default(),
        );
        assert_eq!(item.status_color(), Color::Green);
    }

    // WorkspacePopup spinner rendering test
    #[test]
    fn workspace_popup_renders_with_spinner_when_loading() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::BranchInput);
        let area = Rect::new(0, 0, 60, 25);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::Fetching;

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Fetching"));
    }

    #[test]
    fn workspace_popup_renders_pulling_spinner() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::BranchInput);
        let area = Rect::new(0, 0, 60, 25);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::Pulling {
            path: PathBuf::from("/test"),
        };

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Pulling"));
    }

    #[test]
    fn workspace_popup_renders_deleting_spinner() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &[], "", 0, PopupSection::BranchInput);
        let area = Rect::new(0, 0, 60, 25);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::Deleting {
            path: PathBuf::from("/test"),
        };

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Deleting"));
    }

    #[test]
    fn worktree_loading_state_eq() {
        assert_eq!(WorktreeLoadingState::Idle, WorktreeLoadingState::Idle);
        assert_eq!(
            WorktreeLoadingState::Fetching,
            WorktreeLoadingState::Fetching
        );
        assert_eq!(
            WorktreeLoadingState::Pulling {
                path: PathBuf::from("/a")
            },
            WorktreeLoadingState::Pulling {
                path: PathBuf::from("/a")
            }
        );
        assert_eq!(
            WorktreeLoadingState::Deleting {
                path: PathBuf::from("/b")
            },
            WorktreeLoadingState::Deleting {
                path: PathBuf::from("/b")
            }
        );
    }

    // === SessionTerminatedPopup tests ===

    #[test]
    fn session_terminated_popup_new() {
        let popup = SessionTerminatedPopup::new("test-session", Some(0));
        assert_eq!(popup.session_name, "test-session");
        assert_eq!(popup.exit_code, Some(0));
    }

    #[test]
    fn session_terminated_popup_renders() {
        let popup = SessionTerminatedPopup::new("test-session", Some(0));
        let area = Rect::new(0, 0, 50, 10);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Session Terminated"));
        assert!(output.contains("Session:"));
        assert!(output.contains("test-session"));
        assert!(output.contains("Exit code: 0"));
        assert!(output.contains("[C] Close session"));
        assert!(output.contains("[K] Keep"));
    }

    #[test]
    fn session_terminated_popup_renders_unknown_exit_code() {
        let popup = SessionTerminatedPopup::new("test-session", None);
        let area = Rect::new(0, 0, 50, 10);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Exit code: unknown"));
    }

    #[test]
    fn session_terminated_popup_renders_small_area() {
        let popup = SessionTerminatedPopup::new("test", Some(1));
        let area = Rect::new(0, 0, 30, 4);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        // Small area may not show hint, but should show title
        assert!(output.contains("Session Terminated"));
    }

    // === ActionSelectPopup tests ===

    #[test]
    fn action_select_popup_state_new() {
        let state = ActionSelectPopupState::new();
        assert_eq!(state.selected(), Some(0));
    }

    #[test]
    fn action_select_popup_state_select_next() {
        let mut state = ActionSelectPopupState::new();
        state.select_next(3);
        assert_eq!(state.selected(), Some(1));
        state.select_next(3);
        assert_eq!(state.selected(), Some(2));
        state.select_next(3);
        assert_eq!(state.selected(), Some(0)); // wraps
    }

    #[test]
    fn action_select_popup_state_select_prev() {
        let mut state = ActionSelectPopupState::new();
        state.select_prev(3);
        assert_eq!(state.selected(), Some(2)); // wraps to end
        state.select_prev(3);
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn action_select_popup_state_empty_list() {
        let mut state = ActionSelectPopupState::new();
        state.select_next(0); // should not panic
        state.select_prev(0); // should not panic
    }

    #[test]
    fn action_select_popup_renders() {
        use crate::github::ActionType;

        let choices = vec![
            ActionChoice {
                branch: "feat/issue-42".to_string(),
                action: ActionType::Implement,
                prompt: "Implement feature #42".to_string(),
            },
            ActionChoice {
                branch: "survey/issue-42".to_string(),
                action: ActionType::Survey,
                prompt: "Survey codebase for #42".to_string(),
            },
        ];
        let popup = ActionSelectPopup::new(42, &choices);
        let area = Rect::new(0, 0, 80, 10);
        let mut buf = Buffer::empty(area);
        let mut state = ActionSelectPopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Issue #42"));
        assert!(output.contains("[+]")); // implement icon
        assert!(output.contains("[?]")); // survey icon
        assert!(output.contains("feat/issue-42"));
        assert!(output.contains("Implement"));
    }

    #[test]
    fn action_select_popup_truncate() {
        let short = ActionSelectPopup::truncate("short", 10);
        assert_eq!(short, "short");

        let long = ActionSelectPopup::truncate("this is a very long string", 15);
        assert_eq!(long, "this is a ve...");
    }

    #[test]
    fn action_select_popup_action_color() {
        assert_eq!(
            ActionSelectPopup::action_color(ActionType::Implement),
            Color::Green
        );
        assert_eq!(
            ActionSelectPopup::action_color(ActionType::Survey),
            Color::Cyan
        );
        assert_eq!(
            ActionSelectPopup::action_color(ActionType::Bugfix),
            Color::Red
        );
        assert_eq!(
            ActionSelectPopup::action_color(ActionType::Refactor),
            Color::Yellow
        );
        assert_eq!(
            ActionSelectPopup::action_color(ActionType::Docs),
            Color::Magenta
        );
    }

    // === ConfirmPermissionsPopup tests ===

    #[test]
    fn confirm_permissions_popup_new() {
        let popup = ConfirmPermissionsPopup::new("feat/issue-42");
        assert!(!popup.selected_yes);
    }

    #[test]
    fn confirm_permissions_popup_select_yes() {
        let popup = ConfirmPermissionsPopup::new("feat/issue-42").select_yes();
        assert!(popup.selected_yes);
    }

    #[test]
    fn confirm_permissions_popup_select_no() {
        let popup = ConfirmPermissionsPopup::new("feat/issue-42")
            .select_yes()
            .select_no();
        assert!(!popup.selected_yes);
    }

    #[test]
    fn confirm_permissions_popup_renders() {
        let popup = ConfirmPermissionsPopup::new("feat/issue-42");
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("Dangerous Permissions"));
        assert!(output.contains("--dangerously-skip-permissions"));
        assert!(output.contains("feat/issue-42"));
        assert!(output.contains("[Y]es"));
        assert!(output.contains("[N]o"));
    }

    #[test]
    fn confirm_permissions_popup_renders_yes_selected() {
        let popup = ConfirmPermissionsPopup::new("test-branch").select_yes();
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_string(&buf);
        assert!(output.contains("test-branch"));
    }

    // === Additional Coverage Tests ===

    #[test]
    fn worktree_loading_state_fetching_issues_eq() {
        assert_eq!(
            WorktreeLoadingState::FetchingIssues,
            WorktreeLoadingState::FetchingIssues
        );
    }

    #[test]
    fn worktree_loading_state_generating_actions_eq() {
        assert_eq!(
            WorktreeLoadingState::GeneratingActions { issue_number: 42 },
            WorktreeLoadingState::GeneratingActions { issue_number: 42 }
        );
    }

    #[test]
    fn workspace_popup_state_is_loading_fetching_issues() {
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::FetchingIssues;
        assert!(state.is_loading());
    }

    #[test]
    fn workspace_popup_state_is_loading_generating_actions() {
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::GeneratingActions { issue_number: 42 };
        assert!(state.is_loading());
    }

    #[test]
    fn workspace_popup_state_loading_message_fetching_issues() {
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::FetchingIssues;
        assert_eq!(state.loading_message(), "Loading issues...");
    }

    #[test]
    fn workspace_popup_state_loading_message_generating_actions() {
        let mut state = WorkspacePopupState::new();
        state.loading = WorktreeLoadingState::GeneratingActions { issue_number: 42 };
        assert_eq!(state.loading_message(), "Generating actions...");
    }

    #[test]
    fn action_select_popup_state_select_next_no_initial_selection() {
        let mut state = ActionSelectPopupState::new();
        // Clear the initial selection
        state.list_state = ListState::default();
        assert_eq!(state.selected(), None);

        state.select_next(3);
        assert_eq!(state.selected(), Some(0));
    }

    #[test]
    fn action_select_popup_state_select_prev_no_initial_selection() {
        let mut state = ActionSelectPopupState::new();
        // Clear the initial selection
        state.list_state = ListState::default();
        assert_eq!(state.selected(), None);

        state.select_prev(3);
        assert_eq!(state.selected(), Some(0));
    }

    #[test]
    fn workspace_popup_renders_with_issues() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let issues = vec![
            IssueItem::new(1, "First issue", "bug"),
            IssueItem::new(2, "Second issue", "enhancement"),
        ];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &issues, "", 0, PopupSection::Issues);
        let area = Rect::new(0, 0, 80, 25);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("#1"));
        assert!(output.contains("First issue"));
        assert!(output.contains("[bug]"));
    }

    #[test]
    fn workspace_popup_renders_issues_without_labels() {
        let sessions: Vec<SessionItem> = vec![];
        let worktrees: Vec<WorktreeItem> = vec![];
        let issues = vec![IssueItem::new(42, "No labels issue", "")];
        let popup =
            WorkspacePopup::new(&sessions, &worktrees, &issues, "", 0, PopupSection::Issues);
        let area = Rect::new(0, 0, 80, 25);
        let mut buf = Buffer::empty(area);
        let mut state = WorkspacePopupState::new();

        popup.render(area, &mut buf, &mut state);

        let output = buffer_to_string(&buf);
        assert!(output.contains("#42"));
        assert!(output.contains("No labels issue"));
    }

    #[test]
    fn issue_item_new() {
        let item = IssueItem::new(42, "Test issue", "bug, feature");
        assert_eq!(item.number, 42);
        assert_eq!(item.title, "Test issue");
        assert_eq!(item.labels, "bug, feature");
    }

    #[test]
    fn issue_item_new_empty_labels() {
        let item = IssueItem::new(1, "Simple", "");
        assert_eq!(item.number, 1);
        assert_eq!(item.title, "Simple");
        assert!(item.labels.is_empty());
    }

    mod snapshots {
        use super::*;
        use crate::tui::test_utils::render_to_snapshot;
        use insta::assert_snapshot;

        #[test]
        fn confirm_quit_no_selected() {
            let popup = ConfirmQuitPopup::new();
            assert_snapshot!(render_to_snapshot(popup, 40, 6));
        }

        #[test]
        fn confirm_quit_yes_selected() {
            let popup = ConfirmQuitPopup::new().select_yes();
            assert_snapshot!(render_to_snapshot(popup, 40, 6));
        }

        #[test]
        fn error_popup_short_message() {
            let popup = ErrorPopup::new("Connection failed");
            assert_snapshot!(render_to_snapshot(popup, 40, 8));
        }

        #[test]
        fn session_terminated_with_exit_code() {
            let popup = SessionTerminatedPopup::new("my-session", Some(0));
            assert_snapshot!(render_to_snapshot(popup, 45, 8));
        }

        #[test]
        fn session_terminated_unknown_exit() {
            let popup = SessionTerminatedPopup::new("crashed", None);
            assert_snapshot!(render_to_snapshot(popup, 45, 8));
        }
    }
}
