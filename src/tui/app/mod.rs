//! TUI application module.
//!
//! Contains state machine, actions, and main application logic.

mod action;
mod handlers;
mod input;
mod render;
mod state;
mod tuiapp;

pub use action::AppAction;
pub use state::{AppState, IssueLoadingPhase, PreviousState, SessionSnapshot};
pub use tuiapp::TuiApp;
