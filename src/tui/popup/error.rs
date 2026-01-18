//! Error popup widgets.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Clear, Widget},
};

use super::{PopupSizing, SizeHint};
use crate::tui::theme::{self, BlockVariant};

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

impl PopupSizing for ErrorPopup<'_> {
    #[allow(clippy::cast_possible_truncation)] // Safe: clamped to max 20
    fn size_hint(&self) -> SizeHint {
        // Dynamic: min_height based on message line count
        let line_count = self.message.lines().count().max(1);
        // border(2) + message lines + hint(1) + padding(1)
        let min_height = (line_count + 4).min(20) as u16;
        SizeHint::percent(50, 30)
            .with_min_width(35)
            .with_min_height(min_height)
    }
}

impl Widget for ErrorPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = theme::block(" Error ", BlockVariant::Error);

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

impl PopupSizing for SessionTerminatedPopup<'_> {
    fn size_hint(&self) -> SizeHint {
        // Static: fixed content (session name, exit code, hint)
        SizeHint::percent(50, 25)
            .with_min_width(40)
            .with_min_height(7)
    }
}

impl Widget for SessionTerminatedPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);

        let block = theme::block(" Session Terminated ", BlockVariant::Warning);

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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tui::test_utils::buffer_to_text;

    // ErrorPopup tests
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

        let output = buffer_to_text(&buf);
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

        let output = buffer_to_text(&buf);
        assert!(output.contains("Error"));
    }

    #[test]
    fn error_popup_renders_long_message() {
        let long_msg = "This is a very long error message that should be wrapped to fit within the popup boundaries";
        let popup = ErrorPopup::new(long_msg);
        let area = Rect::new(0, 0, 30, 10);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_text(&buf);
        assert!(output.contains("Error"));
    }

    // SessionTerminatedPopup tests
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

        let output = buffer_to_text(&buf);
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

        let output = buffer_to_text(&buf);
        assert!(output.contains("Exit code: unknown"));
    }

    #[test]
    fn session_terminated_popup_renders_small_area() {
        let popup = SessionTerminatedPopup::new("test", Some(1));
        let area = Rect::new(0, 0, 30, 4);
        let mut buf = Buffer::empty(area);

        popup.render(area, &mut buf);

        let output = buffer_to_text(&buf);
        // Small area may not show hint, but should show title
        assert!(output.contains("Session Terminated"));
    }

    mod snapshots {
        use super::*;
        use crate::tui::test_utils::render_to_snapshot;
        use insta::assert_snapshot;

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
