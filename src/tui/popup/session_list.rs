//! Session list popup widget.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, StatefulWidget, Widget},
};

use super::items::SessionItem;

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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tui::tabs::StatusIndicator;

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
        let output = buffer_to_string(&buf);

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
        let output = buffer_to_string(&buf);
        assert!(output.contains('>'));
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
}
