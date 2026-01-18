//! TUI module for tazuna terminal interface.
//!
//! Provides ratatui-based UI components for multi-session management.

pub mod app;
pub mod components;
pub mod popup;
pub mod status_bar;
pub mod tabs;
pub mod terminal;
pub mod theme;
pub mod welcome;

#[cfg(test)]
pub mod test_utils;

pub use app::{AppAction, AppState, TuiApp};
