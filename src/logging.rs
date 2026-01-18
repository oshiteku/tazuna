//! Logging configuration and session log management.
//!
//! Provides file-based logging for tracing output and session terminal logs.

use std::fs;
use std::io;
use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::fmt::writer::MakeWriterExt;

/// Initialize file-based logging with daily rotation.
///
/// Creates log directory if needed and configures tracing to write to
/// `{log_dir}/tazuna.YYYY-MM-DD.log`.
///
/// Returns a `WorkerGuard` that must be held for logging to function.
/// Dropping the guard flushes pending logs.
///
/// # Errors
/// Returns error if log directory creation fails.
pub fn init_file_logging(log_dir: &Path) -> io::Result<WorkerGuard> {
    fs::create_dir_all(log_dir)?;

    let file_appender = tracing_appender::rolling::daily(log_dir, "tazuna.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::fmt()
        .with_writer(non_blocking.with_max_level(tracing::Level::DEBUG))
        .with_ansi(false)
        .init();

    Ok(guard)
}

/// Save session terminal output to log file.
///
/// Writes session content to `{log_dir}/sessions/{session_id}.log`.
/// Creates sessions subdirectory if needed.
///
/// # Errors
/// Returns error if directory creation or file write fails.
pub fn save_session_log(log_dir: &Path, session_id: &str, content: &str) -> io::Result<()> {
    let sessions_dir = log_dir.join("sessions");
    fs::create_dir_all(&sessions_dir)?;

    let log_path = sessions_dir.join(format!("{session_id}.log"));
    fs::write(log_path, content)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn save_session_log_creates_file() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let log_dir = temp.path();
        let session_id = "test-session-123";
        let content = "Line 1\nLine 2\nLine 3";

        save_session_log(log_dir, session_id, content).expect("save should succeed");

        let log_path = log_dir.join("sessions").join("test-session-123.log");
        assert!(log_path.exists());
        let saved = fs::read_to_string(log_path).expect("read log");
        assert_eq!(saved, content);
    }

    #[test]
    fn save_session_log_creates_sessions_dir() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let log_dir = temp.path();

        save_session_log(log_dir, "s1", "content").expect("save should succeed");

        assert!(log_dir.join("sessions").is_dir());
    }

    #[test]
    fn save_session_log_overwrites_existing() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let log_dir = temp.path();

        save_session_log(log_dir, "s1", "old").expect("first save");
        save_session_log(log_dir, "s1", "new").expect("second save");

        let log_path = log_dir.join("sessions").join("s1.log");
        let saved = fs::read_to_string(log_path).expect("read log");
        assert_eq!(saved, "new");
    }

    #[test]
    fn save_session_log_handles_empty_content() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let log_dir = temp.path();

        save_session_log(log_dir, "empty", "").expect("save empty");

        let log_path = log_dir.join("sessions").join("empty.log");
        assert!(log_path.exists());
        let saved = fs::read_to_string(log_path).expect("read log");
        assert!(saved.is_empty());
    }
}
