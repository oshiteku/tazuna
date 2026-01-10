//! Status bar widget for TUI.
//!
//! Displays session count, active session name, and notification indicators.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Widget,
};

/// Status bar displaying session information
#[derive(Debug, Clone)]
pub struct StatusBar<'a> {
    /// Current session count
    pub session_count: usize,
    /// Maximum allowed sessions
    pub max_sessions: usize,
    /// Active session name (if any)
    pub active_session: Option<&'a str>,
    /// Active session branch (if any)
    pub active_branch: Option<&'a str>,
    /// Pending notification count
    pub notifications: usize,
}

impl<'a> StatusBar<'a> {
    /// Create new status bar
    #[must_use]
    pub fn new(session_count: usize, max_sessions: usize) -> Self {
        Self {
            session_count,
            max_sessions,
            active_session: None,
            active_branch: None,
            notifications: 0,
        }
    }

    /// Set active session name
    #[must_use]
    pub fn active_session(mut self, name: &'a str) -> Self {
        self.active_session = Some(name);
        self
    }

    /// Set active branch name
    #[must_use]
    pub fn active_branch(mut self, branch: &'a str) -> Self {
        self.active_branch = Some(branch);
        self
    }

    /// Set notification count
    #[must_use]
    pub fn notifications(mut self, count: usize) -> Self {
        self.notifications = count;
        self
    }
}

impl Widget for StatusBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }

        let mut spans = vec![
            Span::styled(" Sessions: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{}/{}", self.session_count, self.max_sessions),
                Style::default().fg(Color::Cyan),
            ),
        ];

        if let Some(name) = self.active_session {
            spans.push(Span::styled(
                " | Active: ",
                Style::default().fg(Color::Gray),
            ));
            spans.push(Span::styled(name, Style::default().fg(Color::Green)));
            if let Some(branch) = self.active_branch {
                spans.push(Span::styled(
                    format!(" ({branch})"),
                    Style::default().fg(Color::Gray),
                ));
            }
        }

        if self.notifications > 0 {
            spans.push(Span::styled(" | ", Style::default().fg(Color::Gray)));
            spans.push(Span::styled(
                format!("[!] {} pending", self.notifications),
                Style::default().fg(Color::Yellow),
            ));
        }

        let line = Line::from(spans);
        buf.set_line(area.x, area.y, &line, area.width);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn buffer_to_string(buf: &Buffer) -> String {
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push(buf[(x, y)].symbol().chars().next().unwrap_or(' '));
            }
            s.push('\n');
        }
        s.trim_end().to_string()
    }

    #[test]
    fn test_status_bar_renders_count() {
        let status = StatusBar::new(3, 10);
        let area = Rect::new(0, 0, 40, 1);
        let mut buf = Buffer::empty(area);

        status.render(area, &mut buf);
        let output = buffer_to_string(&buf);

        assert!(output.contains("Sessions:"));
        assert!(output.contains("3/10"));
    }

    #[test]
    fn test_status_bar_renders_active_name() {
        let status = StatusBar::new(2, 10).active_session("feature-auth");
        let area = Rect::new(0, 0, 60, 1);
        let mut buf = Buffer::empty(area);

        status.render(area, &mut buf);
        let output = buffer_to_string(&buf);

        assert!(output.contains("Active:"));
        assert!(output.contains("feature-auth"));
    }

    #[test]
    fn test_status_bar_renders_active_branch() {
        let status = StatusBar::new(2, 10)
            .active_session("my-session")
            .active_branch("main");
        let area = Rect::new(0, 0, 80, 1);
        let mut buf = Buffer::empty(area);

        status.render(area, &mut buf);
        let output = buffer_to_string(&buf);

        assert!(output.contains("Active:"));
        assert!(output.contains("my-session"));
        assert!(output.contains("(main)"));
    }

    #[test]
    fn test_status_bar_renders_notifications() {
        let status = StatusBar::new(1, 10).notifications(5);
        let area = Rect::new(0, 0, 50, 1);
        let mut buf = Buffer::empty(area);

        status.render(area, &mut buf);
        let output = buffer_to_string(&buf);

        assert!(output.contains("[!]"));
        assert!(output.contains("5 pending"));
    }

    #[test]
    fn test_status_bar_empty_area() {
        let status = StatusBar::new(1, 10);
        let area = Rect::new(0, 0, 40, 0);
        let mut buf = Buffer::empty(area);

        // Should not panic
        status.render(area, &mut buf);
    }

    mod snapshots {
        use super::*;
        use crate::tui::test_utils::render_to_snapshot;
        use insta::assert_snapshot;

        #[test]
        fn minimal_count_only() {
            let status = StatusBar::new(3, 10);
            assert_snapshot!(render_to_snapshot(status, 30, 1));
        }

        #[test]
        fn with_active_session() {
            let status = StatusBar::new(2, 10).active_session("feature-auth");
            assert_snapshot!(render_to_snapshot(status, 50, 1));
        }

        #[test]
        fn with_active_branch() {
            let status = StatusBar::new(2, 10)
                .active_session("my-session")
                .active_branch("main");
            assert_snapshot!(render_to_snapshot(status, 60, 1));
        }

        #[test]
        fn with_notifications() {
            let status = StatusBar::new(1, 10).notifications(5);
            assert_snapshot!(render_to_snapshot(status, 50, 1));
        }

        #[test]
        fn full_combination() {
            let status = StatusBar::new(5, 10)
                .active_session("dev-session")
                .active_branch("feature/login")
                .notifications(3);
            assert_snapshot!(render_to_snapshot(status, 80, 1));
        }
    }
}
