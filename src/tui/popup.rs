//! Popup widgets for TUI.
//!
//! Provides session list popup and notification popups.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, StatefulWidget, Widget},
};

use crate::tui::tabs::StatusIndicator;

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
}

impl SessionItem {
    /// Create new session item
    #[must_use]
    pub fn new(name: impl Into<String>, status: StatusIndicator) -> Self {
        Self {
            name: name.into(),
            status,
        }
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
}
