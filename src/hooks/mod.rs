//! Claude Code hooks integration.
//!
//! IPC server for Claude Code hooks. Hook configuration is now handled by
//! the jinba plugin (see plugin/ directory).

pub mod event;
pub mod ipc;

pub use event::{HookEvent, HookEventType};
pub use ipc::{HooksClient, HooksServer, default_socket_path};
