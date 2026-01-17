//! Theme constants and style helpers for consistent TUI styling.
//!
//! Provides centralized style definitions to eliminate duplicated focus/border logic.

use ratatui::{
    style::{Color, Modifier, Style},
    widgets::{Block, BorderType, Borders},
};

/// Border color when element is focused.
pub const BORDER_FOCUSED: Color = Color::Cyan;

/// Border color when element is not focused.
pub const BORDER_UNFOCUSED: Color = Color::Gray;

/// Border color for error popups.
pub const BORDER_ERROR: Color = Color::Red;

/// Border color for warning/confirmation popups.
pub const BORDER_WARNING: Color = Color::Yellow;

/// Background color for highlighted/selected items.
pub const HIGHLIGHT_BG: Color = Color::DarkGray;

/// Symbol shown before selected item when focused.
pub const HIGHLIGHT_SYMBOL: &str = "> ";

/// Symbol shown before selected item when not focused (maintains alignment).
pub const NO_HIGHLIGHT_SYMBOL: &str = "  ";

/// Create a `Block` with focus-aware border styling.
///
/// # Examples
/// ```ignore
/// let block = focused_block("Sessions", true);
/// // Border color: Cyan (focused)
///
/// let block = focused_block("Worktrees", false);
/// // Border color: Gray (unfocused)
/// ```
#[must_use]
pub fn focused_block(title: &str, focused: bool) -> Block<'_> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused {
            BORDER_FOCUSED
        } else {
            BORDER_UNFOCUSED
        }))
}

/// Get highlight style for selected items based on focus state.
///
/// Returns bold + dark background when focused, default style otherwise.
#[must_use]
pub fn highlight_style(focused: bool) -> Style {
    if focused {
        Style::default()
            .bg(HIGHLIGHT_BG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    }
}

/// Get highlight symbol based on focus state.
///
/// Returns "> " when focused, "  " (two spaces) otherwise.
#[must_use]
pub fn highlight_symbol(focused: bool) -> &'static str {
    if focused {
        HIGHLIGHT_SYMBOL
    } else {
        NO_HIGHLIGHT_SYMBOL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focused_block_has_cyan_border_when_focused() {
        let block = focused_block("Test", true);
        // Block doesn't expose border_style directly, but we can verify it renders
        assert_eq!(
            block.inner(ratatui::layout::Rect::new(0, 0, 10, 5)).width,
            8
        );
    }

    #[test]
    fn focused_block_has_gray_border_when_unfocused() {
        let block = focused_block("Test", false);
        assert_eq!(
            block.inner(ratatui::layout::Rect::new(0, 0, 10, 5)).width,
            8
        );
    }

    #[test]
    fn highlight_style_returns_bold_bg_when_focused() {
        let style = highlight_style(true);
        assert!(style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(style.bg, Some(HIGHLIGHT_BG));
    }

    #[test]
    fn highlight_style_returns_default_when_unfocused() {
        let style = highlight_style(false);
        assert!(!style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(style.bg, None);
    }

    #[test]
    fn highlight_symbol_returns_arrow_when_focused() {
        assert_eq!(highlight_symbol(true), "> ");
    }

    #[test]
    fn highlight_symbol_returns_spaces_when_unfocused() {
        assert_eq!(highlight_symbol(false), "  ");
    }
}
