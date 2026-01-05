//! TUI module for jinba terminal interface.
//!
//! Provides ratatui-based UI components for multi-session management.

pub mod app;
pub mod popup;
pub mod status_bar;
pub mod tabs;
pub mod terminal;

pub use app::{AppAction, AppState, TuiApp};
