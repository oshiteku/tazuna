//! Tab bar widget for TUI.
//!
//! Displays session tabs with status indicators.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Widget,
};

use crate::session::SessionStatus;

/// Status indicator for session state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusIndicator {
    /// Session starting (yellow)
    Starting,
    /// Session running (green)
    Running,
    /// Session terminated (red)
    Terminated,
}

impl From<&SessionStatus> for StatusIndicator {
    fn from(status: &SessionStatus) -> Self {
        match status {
            SessionStatus::Starting => Self::Starting,
            SessionStatus::Running => Self::Running,
            SessionStatus::Terminated { .. } => Self::Terminated,
        }
    }
}

impl StatusIndicator {
    /// Get color for this indicator
    #[must_use]
    pub const fn color(self) -> Color {
        match self {
            Self::Starting => Color::Yellow,
            Self::Running => Color::Green,
            Self::Terminated => Color::Red,
        }
    }

    /// Get symbol for this indicator
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Starting => "○",
            Self::Running => "●",
            Self::Terminated => "×",
        }
    }
}

/// Tab item representing a session
#[derive(Debug, Clone)]
pub struct TabItem {
    /// Tab title (session name)
    pub title: String,
    /// Status indicator
    pub status: StatusIndicator,
}

impl TabItem {
    /// Create new tab item
    #[must_use]
    pub fn new(title: impl Into<String>, status: StatusIndicator) -> Self {
        Self {
            title: title.into(),
            status,
        }
    }
}

/// Tab bar widget displaying session tabs
#[derive(Debug, Clone)]
pub struct TabBar<'a> {
    /// Tab items
    tabs: &'a [TabItem],
    /// Active tab index
    active_idx: usize,
}

impl<'a> TabBar<'a> {
    /// Create new tab bar
    #[must_use]
    pub fn new(tabs: &'a [TabItem], active_idx: usize) -> Self {
        Self { tabs, active_idx }
    }
}

impl Widget for TabBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 || self.tabs.is_empty() {
            return;
        }

        let mut x = area.x;
        for (i, tab) in self.tabs.iter().enumerate() {
            let is_active = i == self.active_idx;

            // Status indicator
            let indicator = Span::styled(
                format!("{} ", tab.status.symbol()),
                Style::default().fg(tab.status.color()),
            );

            // Tab title
            let title_style = if is_active {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            let title = Span::styled(&tab.title, title_style);

            // Separator
            let sep = Span::styled(" | ", Style::default().fg(Color::DarkGray));

            let spans = vec![indicator, title, sep];
            let line = Line::from(spans);
            #[allow(clippy::cast_possible_truncation)]
            let width = line.width() as u16;

            if x + width <= area.x + area.width {
                buf.set_line(x, area.y, &line, width);
                x += width;
            } else {
                break;
            }
        }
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
    fn test_tab_bar_empty() {
        let tabs: Vec<TabItem> = vec![];
        let tab_bar = TabBar::new(&tabs, 0);
        let area = Rect::new(0, 0, 40, 1);
        let mut buf = Buffer::empty(area);

        // Should not panic
        tab_bar.render(area, &mut buf);
    }

    #[test]
    fn test_tab_bar_renders_tabs() {
        let tabs = vec![
            TabItem::new("session-1", StatusIndicator::Running),
            TabItem::new("session-2", StatusIndicator::Starting),
        ];
        let tab_bar = TabBar::new(&tabs, 0);
        let area = Rect::new(0, 0, 60, 1);
        let mut buf = Buffer::empty(area);

        tab_bar.render(area, &mut buf);
        let output = buffer_to_string(&buf);

        assert!(output.contains("session-1"));
        assert!(output.contains("session-2"));
    }

    #[test]
    fn test_tab_bar_highlights_active() {
        let tabs = vec![
            TabItem::new("tab-a", StatusIndicator::Running),
            TabItem::new("tab-b", StatusIndicator::Running),
        ];
        let tab_bar = TabBar::new(&tabs, 1);
        let area = Rect::new(0, 0, 60, 1);
        let mut buf = Buffer::empty(area);

        tab_bar.render(area, &mut buf);

        // Check that active tab (tab-b) has bold modifier
        // Find position of "tab-b" and check style
        let mut found_active = false;
        for x in 0..buf.area.width {
            let cell = &buf[(x, 0)];
            if cell.symbol() == "t" {
                // Check next cells for "ab-b"
                let mut s = String::new();
                for dx in 0..5 {
                    if x + dx < buf.area.width {
                        s.push_str(buf[(x + dx, 0)].symbol());
                    }
                }
                if s == "tab-b" && cell.modifier.contains(Modifier::BOLD) {
                    found_active = true;
                    break;
                }
            }
        }
        assert!(found_active, "Active tab should have BOLD modifier");
    }

    #[test]
    fn test_status_indicator_from_session_status() {
        assert_eq!(
            StatusIndicator::from(&SessionStatus::Starting),
            StatusIndicator::Starting
        );
        assert_eq!(
            StatusIndicator::from(&SessionStatus::Running),
            StatusIndicator::Running
        );
        assert_eq!(
            StatusIndicator::from(&SessionStatus::Terminated { exit_code: Some(0) }),
            StatusIndicator::Terminated
        );
    }

    #[test]
    fn test_status_indicator_color() {
        assert_eq!(StatusIndicator::Starting.color(), Color::Yellow);
        assert_eq!(StatusIndicator::Running.color(), Color::Green);
        assert_eq!(StatusIndicator::Terminated.color(), Color::Red);
    }

    #[test]
    fn test_status_indicator_symbol() {
        assert_eq!(StatusIndicator::Starting.symbol(), "○");
        assert_eq!(StatusIndicator::Running.symbol(), "●");
        assert_eq!(StatusIndicator::Terminated.symbol(), "×");
    }

    mod snapshots {
        use super::*;
        use crate::tui::test_utils::render_to_snapshot;
        use insta::assert_snapshot;

        #[test]
        fn single_tab_running() {
            let tabs = vec![TabItem::new("session-1", StatusIndicator::Running)];
            let tab_bar = TabBar::new(&tabs, 0);
            assert_snapshot!(render_to_snapshot(tab_bar, 30, 1));
        }

        #[test]
        fn multi_tab_active_highlight() {
            let tabs = vec![
                TabItem::new("tab-a", StatusIndicator::Running),
                TabItem::new("tab-b", StatusIndicator::Running),
            ];
            let tab_bar = TabBar::new(&tabs, 1); // tab-b active
            assert_snapshot!(render_to_snapshot(tab_bar, 40, 1));
        }

        #[test]
        fn mixed_status_indicators() {
            let tabs = vec![
                TabItem::new("running", StatusIndicator::Running),
                TabItem::new("starting", StatusIndicator::Starting),
                TabItem::new("terminated", StatusIndicator::Terminated),
            ];
            let tab_bar = TabBar::new(&tabs, 0);
            assert_snapshot!(render_to_snapshot(tab_bar, 60, 1));
        }

        #[test]
        fn truncation_at_boundary() {
            let tabs = vec![
                TabItem::new("very-long-session-name", StatusIndicator::Running),
                TabItem::new("another-session", StatusIndicator::Starting),
            ];
            let tab_bar = TabBar::new(&tabs, 0);
            // Width too small to fit second tab
            assert_snapshot!(render_to_snapshot(tab_bar, 30, 1));
        }
    }
}
