//! Confirmation popup widgets.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Widget},
};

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

    // ConfirmQuitPopup tests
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

        let output = buffer_to_string(&buf);

        assert!(output.contains("Quit"));
        assert!(output.contains("[Y]es"));
        assert!(output.contains("[N]o"));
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

    // ConfirmPermissionsPopup tests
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
    }
}
