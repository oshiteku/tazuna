//! Claude Code hooks integration.
//!
//! IPC server + settings.json configuration for Claude Code hooks.

pub mod event;
pub mod ipc;
pub mod settings;

pub use event::{HookEvent, HookEventType};
pub use ipc::{HooksClient, HooksServer, default_socket_path};
pub use settings::{configure_hooks, remove_hooks};
