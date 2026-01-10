//! Claude Code plugin management.
//!
//! Handles plugin installation check and setup for jinba hooks.

mod check;
mod install;

pub use check::is_plugin_installed;
pub use install::{install_plugin, plugin_path};
