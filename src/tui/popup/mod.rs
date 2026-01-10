//! Popup widgets for TUI.
//!
//! Provides session list popup, workspace popup, and notification popups.

mod action_select;
mod confirm;
mod error;
mod items;
mod session_list;
mod state;
mod workspace;

use ratatui::layout::Rect;

// Re-export all public types
pub use action_select::ActionSelectPopup;
pub use confirm::{ConfirmPermissionsPopup, ConfirmQuitPopup};
pub use error::{ErrorPopup, SessionTerminatedPopup};
pub use items::{IssueItem, SessionItem, WorktreeItem};
pub use session_list::SessionListPopup;
pub use state::{ActionSelectPopupState, PopupSection, WorkspacePopupState, WorktreeLoadingState};
pub use workspace::WorkspacePopup;

/// Calculate centered rectangle
#[must_use]
pub fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let width = r.width * percent_x / 100;
    let height = r.height * percent_y / 100;
    let x = r.x + (r.width.saturating_sub(width)) / 2;
    let y = r.y + (r.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width, height)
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
}
