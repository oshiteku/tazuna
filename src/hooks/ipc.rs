//! IPC communication via Unix socket.
//!
//! Server receives hook events from `jinba notify` subcommand.

use std::path::{Path, PathBuf};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use crate::error::HooksError;
use crate::hooks::HookEvent;

/// Default socket directory
const SOCKET_DIR: &str = ".jinba/sockets";
/// Default socket name
const SOCKET_NAME: &str = "main.sock";

/// Get default socket path (~/.jinba/sockets/main.sock)
#[must_use]
pub fn default_socket_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(SOCKET_DIR)
        .join(SOCKET_NAME)
}

/// Get socket path for specific PID (~/.jinba/sockets/<pid>.sock)
#[must_use]
pub fn socket_path_for_pid(pid: u32) -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(SOCKET_DIR)
        .join(format!("{pid}.sock"))
}

/// Get socket path for current process
#[must_use]
pub fn current_socket_path() -> PathBuf {
    socket_path_for_pid(std::process::id())
}

/// Extract PID from socket filename (e.g., "1234.sock" → Some(1234))
fn extract_pid_from_socket_path(path: &Path) -> Option<u32> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.parse().ok())
}

/// Check if process with given PID is alive
fn is_process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: kill with signal 0 only checks process existence, no signal sent
        #[allow(clippy::cast_possible_wrap)]
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if result == 0 {
            return true;
        }
        // Check errno: ESRCH means process doesn't exist, EPERM means it exists but no permission
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        errno == libc::EPERM
    }
    #[cfg(not(unix))]
    {
        // Conservative: assume alive on non-Unix platforms
        true
    }
}

/// IPC server listening for hook events
pub struct HooksServer {
    socket_path: PathBuf,
    listener: UnixListener,
    event_tx: mpsc::Sender<HookEvent>,
}

impl HooksServer {
    /// Create server at specified socket path
    pub fn new(socket_path: &Path, event_tx: mpsc::Sender<HookEvent>) -> Result<Self, HooksError> {
        // Ensure socket directory exists
        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent).map_err(HooksError::IpcFailed)?;
        }

        // Stale socket detection and cleanup
        if socket_path.exists() {
            if let Some(pid) = extract_pid_from_socket_path(socket_path) {
                if is_process_alive(pid) {
                    return Err(HooksError::SocketInUse(socket_path.to_path_buf()));
                }
                info!("Removing stale socket from dead process {pid}");
            }
            std::fs::remove_file(socket_path).map_err(HooksError::IpcFailed)?;
        }

        let listener = UnixListener::bind(socket_path).map_err(HooksError::IpcFailed)?;

        info!("HooksServer listening on {}", socket_path.display());

        Ok(Self {
            socket_path: socket_path.to_path_buf(),
            listener,
            event_tx,
        })
    }

    /// Create server at default path
    pub fn with_default_path(event_tx: mpsc::Sender<HookEvent>) -> Result<Self, HooksError> {
        Self::new(&default_socket_path(), event_tx)
    }

    /// Run server loop (spawn as tokio task)
    pub async fn run(self) {
        loop {
            match self.listener.accept().await {
                Ok((stream, _addr)) => {
                    let event_tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        if let Err(e) = handle_connection(stream, event_tx).await {
                            warn!("Connection handler error: {e}");
                        }
                    });
                }
                Err(e) => {
                    error!("Failed to accept connection: {e}");
                }
            }
        }
    }

    /// Cleanup socket file
    fn cleanup(&self) {
        if self.socket_path.exists()
            && let Err(e) = std::fs::remove_file(&self.socket_path)
        {
            warn!("Failed to remove socket file: {e}");
        }
    }
}

impl Drop for HooksServer {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// Handle single client connection
async fn handle_connection(
    stream: UnixStream,
    event_tx: mpsc::Sender<HookEvent>,
) -> Result<(), HooksError> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    // Read single JSON line per connection
    let bytes_read = reader
        .read_line(&mut line)
        .await
        .map_err(HooksError::IpcFailed)?;

    if bytes_read == 0 {
        return Ok(()); // EOF
    }

    let event: HookEvent =
        serde_json::from_str(line.trim()).map_err(|e| HooksError::ParseFailed(e.to_string()))?;

    debug!("Received hook event: {:?}", event.event_type);

    event_tx
        .send(event)
        .await
        .map_err(|e| HooksError::IpcFailed(std::io::Error::other(e.to_string())))?;

    Ok(())
}

/// IPC client for `jinba notify` subcommand
pub struct HooksClient {
    socket_path: PathBuf,
}

impl HooksClient {
    /// Create client with specified socket path
    #[must_use]
    pub fn new(socket_path: PathBuf) -> Self {
        Self { socket_path }
    }

    /// Create client from `JINBA_SOCKET_PATH` environment variable
    pub fn from_env() -> Result<Self, HooksError> {
        let path = std::env::var("JINBA_SOCKET_PATH")
            .map_err(|_| HooksError::MissingEnv("JINBA_SOCKET_PATH".to_string()))?;
        Ok(Self::new(PathBuf::from(path)))
    }

    /// Send hook event to main process
    pub async fn send(&self, event: &HookEvent) -> Result<(), HooksError> {
        if !self.socket_path.exists() {
            return Err(HooksError::SocketNotFound(self.socket_path.clone()));
        }

        let mut stream = UnixStream::connect(&self.socket_path)
            .await
            .map_err(HooksError::IpcFailed)?;

        let json =
            serde_json::to_string(event).map_err(|e| HooksError::ParseFailed(e.to_string()))?;

        stream
            .write_all(json.as_bytes())
            .await
            .map_err(HooksError::IpcFailed)?;
        stream
            .write_all(b"\n")
            .await
            .map_err(HooksError::IpcFailed)?;
        stream.flush().await.map_err(HooksError::IpcFailed)?;

        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::hooks::HookEventType;
    use crate::session::SessionId;
    use serde_json::json;
    use std::time::Duration;
    use uuid::Uuid;

    fn test_session_id() -> SessionId {
        SessionId::from(Uuid::new_v4())
    }

    fn test_event() -> HookEvent {
        HookEvent::from_payload(
            test_session_id(),
            json!({
                "hook_event_name": "Notification",
                "message": "Test notification"
            }),
        )
        .expect("create test event")
    }

    #[test]
    fn default_socket_path_contains_jinba() {
        let path = default_socket_path();
        assert!(path.to_string_lossy().contains(".jinba"));
        assert!(path.to_string_lossy().contains("main.sock"));
    }

    #[test]
    fn default_socket_path_structure() {
        let path = default_socket_path();
        // Should end with sockets/main.sock
        assert!(path.ends_with("sockets/main.sock"));
        // Should be absolute path
        assert!(path.is_absolute() || path.starts_with(".")); // fallback starts with .
    }

    #[tokio::test]
    async fn server_with_default_path_creates_socket() {
        let (tx, _rx) = mpsc::channel(16);
        let expected_path = default_socket_path();
        // This tests with_default_path and the default socket path creation
        let result = HooksServer::with_default_path(tx);
        // May succeed or fail depending on permissions, but tests the code path
        if let Ok(server) = result {
            assert!(expected_path.exists());
            drop(server);
        }
    }

    #[tokio::test]
    async fn server_drop_removes_socket() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let socket_path = temp.path().join("cleanup-test.sock");
        let (tx, _rx) = mpsc::channel(16);

        let server = HooksServer::new(&socket_path, tx).expect("create server");
        assert!(socket_path.exists());

        drop(server);
        assert!(!socket_path.exists());
    }

    #[tokio::test]
    async fn server_creates_socket_file() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let socket_path = temp.path().join("test.sock");
        let (tx, _rx) = mpsc::channel(16);

        let server = HooksServer::new(&socket_path, tx).expect("create server");
        assert!(socket_path.exists());

        drop(server);
        assert!(!socket_path.exists()); // Cleaned up on drop
    }

    #[tokio::test]
    async fn server_removes_existing_socket() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let socket_path = temp.path().join("test.sock");
        let (tx, _rx) = mpsc::channel(16);

        // Create first server
        let server1 = HooksServer::new(&socket_path, tx.clone()).expect("create server 1");
        drop(server1);

        // Create second server at same path
        let server2 = HooksServer::new(&socket_path, tx).expect("create server 2");
        assert!(socket_path.exists());
        drop(server2);
    }

    #[tokio::test]
    async fn client_server_communication() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let socket_path = temp.path().join("test.sock");
        let (tx, mut rx) = mpsc::channel(16);

        let server = HooksServer::new(&socket_path, tx).expect("create server");
        let server_handle = tokio::spawn(server.run());

        // Give server time to start accepting
        tokio::time::sleep(Duration::from_millis(50)).await;

        let client = HooksClient::new(socket_path);
        let event = test_event();
        client.send(&event).await.expect("send event");

        // Receive event with timeout
        let received = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("timeout")
            .expect("receive event");

        assert_eq!(received.event_type, HookEventType::Notification);
        assert_eq!(received.message(), Some("Test notification".to_string()));

        server_handle.abort();
    }

    #[tokio::test]
    async fn client_socket_not_found() {
        let client = HooksClient::new(PathBuf::from("/nonexistent/socket.sock"));
        let event = test_event();
        let result = client.send(&event).await;
        assert!(matches!(result, Err(HooksError::SocketNotFound(_))));
    }

    #[tokio::test]
    async fn server_handles_empty_connection() {
        use tokio::net::UnixStream;

        let temp = tempfile::tempdir().expect("create tempdir");
        let socket_path = temp.path().join("eof-test.sock");
        let (tx, _rx) = mpsc::channel(16);

        let server = HooksServer::new(&socket_path, tx).expect("create server");
        let server_handle = tokio::spawn(server.run());

        // Give server time to start
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        // Connect and immediately close (EOF)
        let stream = UnixStream::connect(&socket_path).await.expect("connect");
        drop(stream);

        // Give server time to handle EOF
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        server_handle.abort();
    }

    #[test]
    #[serial_test::serial]
    fn hooks_client_from_env_success() {
        // SAFETY: serial_test ensures no concurrent access to env vars
        unsafe {
            std::env::set_var("JINBA_SOCKET_PATH", "/tmp/test-socket.sock");
        }
        let result = HooksClient::from_env();
        // SAFETY: serial_test ensures no concurrent access to env vars
        unsafe {
            std::env::remove_var("JINBA_SOCKET_PATH");
        }

        assert!(result.is_ok());
    }

    #[test]
    #[serial_test::serial]
    fn hooks_client_from_env_missing() {
        // SAFETY: serial_test ensures no concurrent access to env vars
        unsafe {
            std::env::remove_var("JINBA_SOCKET_PATH");
        }
        let result = HooksClient::from_env();

        assert!(matches!(result, Err(HooksError::MissingEnv(_))));
    }

    // Phase 1: PID-based socket path tests

    #[test]
    fn socket_path_for_pid_contains_pid() {
        let path = socket_path_for_pid(1234);
        assert!(path.to_string_lossy().ends_with("1234.sock"));
    }

    #[test]
    fn socket_path_for_pid_zero() {
        let path = socket_path_for_pid(0);
        assert!(path.to_string_lossy().ends_with("0.sock"));
    }

    #[test]
    fn socket_path_for_pid_structure() {
        let path = socket_path_for_pid(5678);
        // Should be in .jinba/sockets directory
        assert!(path.to_string_lossy().contains(".jinba/sockets"));
    }

    #[test]
    fn current_socket_path_uses_process_id() {
        let path = current_socket_path();
        let expected_suffix = format!("{}.sock", std::process::id());
        assert!(path.to_string_lossy().ends_with(&expected_suffix));
    }

    #[test]
    fn extract_pid_from_socket_path_numeric() {
        let path = PathBuf::from("/tmp/1234.sock");
        assert_eq!(extract_pid_from_socket_path(&path), Some(1234));
    }

    #[test]
    fn extract_pid_from_socket_path_main_sock() {
        let path = PathBuf::from("/tmp/main.sock");
        assert_eq!(extract_pid_from_socket_path(&path), None);
    }

    #[test]
    fn extract_pid_from_socket_path_non_numeric() {
        let path = PathBuf::from("/tmp/abc.sock");
        assert_eq!(extract_pid_from_socket_path(&path), None);
    }

    #[test]
    fn extract_pid_from_socket_path_mixed() {
        let path = PathBuf::from("/tmp/pid1234.sock");
        assert_eq!(extract_pid_from_socket_path(&path), None);
    }

    // Phase 2: Process alive detection tests

    #[test]
    fn is_process_alive_self() {
        // Current process should always be alive
        assert!(is_process_alive(std::process::id()));
    }

    #[test]
    #[cfg(unix)]
    fn is_process_alive_init() {
        // PID 1 (init/systemd) should always exist on Unix
        assert!(is_process_alive(1));
    }

    #[test]
    fn is_process_alive_dead_process() {
        // Use a high but valid PID range value that's extremely unlikely to exist
        // Linux max PID is typically 4194304 (2^22), so 999_999_999 should not exist
        // but won't overflow to special values when cast to pid_t
        assert!(!is_process_alive(999_999_999));
    }

    // Phase 4: HooksServer stale detection tests

    #[tokio::test]
    async fn server_cleans_up_stale_socket() {
        let temp = tempfile::tempdir().expect("create tempdir");
        // Use a PID that definitely doesn't exist
        let socket_path = temp.path().join("999999999.sock");
        let (tx, _rx) = mpsc::channel(16);

        // Create a fake stale socket file
        std::fs::write(&socket_path, "").expect("create fake socket");
        assert!(socket_path.exists());

        // Server should detect stale socket and succeed
        let server = HooksServer::new(&socket_path, tx).expect("create server with stale cleanup");
        assert!(socket_path.exists()); // New socket created

        drop(server);
    }

    #[tokio::test]
    async fn server_rejects_socket_in_use() {
        let temp = tempfile::tempdir().expect("create tempdir");
        // Use current process PID - socket would be "in use"
        let socket_path = temp.path().join(format!("{}.sock", std::process::id()));
        let (tx, _rx) = mpsc::channel(16);

        // Create a fake socket file with current PID
        std::fs::write(&socket_path, "").expect("create fake socket");
        assert!(socket_path.exists());

        // Server should detect socket is in use and fail
        let result = HooksServer::new(&socket_path, tx);
        assert!(matches!(result, Err(HooksError::SocketInUse(_))));
    }

    #[tokio::test]
    async fn server_allows_non_pid_socket_cleanup() {
        let temp = tempfile::tempdir().expect("create tempdir");
        // Use a non-PID socket name (legacy format)
        let socket_path = temp.path().join("legacy.sock");
        let (tx, _rx) = mpsc::channel(16);

        // Create a fake legacy socket file
        std::fs::write(&socket_path, "").expect("create fake socket");
        assert!(socket_path.exists());

        // Server should clean up legacy socket without PID check
        let server = HooksServer::new(&socket_path, tx).expect("create server with legacy cleanup");
        assert!(socket_path.exists()); // New socket created

        drop(server);
    }
}
