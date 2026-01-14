//! Claude Code hooks integration.
//!
//! IPC server for Claude Code hooks. Hook configuration is now handled by
//! the tazuna plugin (see plugin/ directory).

pub mod event;
pub mod ipc;

pub use event::{HookEvent, HookEventType};
pub use ipc::{
    HooksClient, HooksServer, current_socket_path, default_socket_path, socket_path_for_pid,
};
