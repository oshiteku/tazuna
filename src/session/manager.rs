//! Session manager for orchestrating multiple PTY sessions.
//!
//! Uses channel-based message passing for async command/event flow.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};

use crate::config::PullStrategy;
use crate::error::SessionError;
use crate::github::GitHubClient;
use crate::session::osc::OscParser;
use crate::session::pty::{PtyChild, PtyConfig, PtyHandle};
use crate::session::{Session, SessionId, SessionStatus};
use crate::worktree::WorktreeManager;

/// Auto-input step for session initialization
#[derive(Debug, Clone)]
pub struct AutoInputStep {
    /// Data to send
    pub data: Vec<u8>,
    /// Delay in milliseconds before sending
    pub delay_ms: u64,
}

/// Commands sent to `SessionManager`
#[derive(Debug)]
pub enum SessionCommand {
    /// Create new session
    Create {
        /// Command to execute
        cmd: String,
        /// Command arguments
        args: Vec<String>,
        /// Working directory
        cwd: Option<PathBuf>,
        /// Custom branch name for worktree (None = auto-generate)
        branch_name: Option<String>,
        /// Terminal rows
        rows: u16,
        /// Terminal columns
        cols: u16,
        /// Response channel
        response_tx: oneshot::Sender<Result<SessionId, SessionError>>,
    },
    /// Terminate session
    Terminate {
        /// Session to terminate
        id: SessionId,
        /// Response channel
        response_tx: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Send input to session
    SendInput {
        /// Target session
        id: SessionId,
        /// Input data
        data: Vec<u8>,
    },
    /// Resize session terminal
    Resize {
        /// Target session
        id: SessionId,
        /// New row count
        rows: u16,
        /// New column count
        cols: u16,
    },
    /// List all sessions
    List {
        /// Response channel
        response_tx: oneshot::Sender<Vec<Session>>,
    },
    /// Create session from existing worktree (adopt)
    CreateFromWorktree {
        /// Path to the existing worktree
        worktree_path: PathBuf,
        /// Command to execute
        cmd: String,
        /// Command arguments
        args: Vec<String>,
        /// Terminal rows
        rows: u16,
        /// Terminal columns
        cols: u16,
        /// Response channel
        response_tx: oneshot::Sender<Result<SessionId, SessionError>>,
    },
    /// List available worktrees (not yet adopted as sessions)
    ListWorktrees {
        /// Response channel
        response_tx: oneshot::Sender<Vec<crate::worktree::WorktreeInfo>>,
    },
    /// Delete worktree (no active session)
    DeleteWorktree {
        /// Path to the worktree to delete
        path: PathBuf,
        /// Response channel
        response_tx: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Git pull on worktree
    PullWorktree {
        /// Path to the worktree to pull
        path: PathBuf,
        /// Response channel
        response_tx: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Git fetch on worktree (update remote tracking info)
    FetchWorktree {
        /// Path to the worktree to fetch
        path: PathBuf,
        /// Response channel
        response_tx: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Get git status for a worktree
    GetWorktreeStatus {
        /// Path to the worktree
        path: PathBuf,
        /// Response channel
        response_tx: oneshot::Sender<Result<crate::worktree::GitWorktreeStatus, SessionError>>,
    },
    /// Refresh worktrees asynchronously (fetch + status)
    RefreshWorktreesAsync,
    /// Delete worktree asynchronously (no response channel)
    DeleteWorktreeAsync {
        /// Path to the worktree to delete
        path: PathBuf,
    },
    /// Git pull on worktree asynchronously (no response channel)
    PullWorktreeAsync {
        /// Path to the worktree to pull
        path: PathBuf,
    },
    /// Close terminated session (remove from TUI, cleanup worktree)
    CloseSession {
        /// Session to close
        id: SessionId,
        /// Response channel (returns worktree path if cleaned)
        response_tx: oneshot::Sender<Result<Option<PathBuf>, SessionError>>,
    },
    /// Create new session with auto-input sequence
    CreateWithAutoInput {
        /// Command to execute
        cmd: String,
        /// Command arguments
        args: Vec<String>,
        /// Working directory
        cwd: Option<PathBuf>,
        /// Custom branch name for worktree (None = auto-generate)
        branch_name: Option<String>,
        /// Terminal rows
        rows: u16,
        /// Terminal columns
        cols: u16,
        /// Auto-input steps to execute after session starts
        auto_input: Vec<AutoInputStep>,
        /// Response channel
        response_tx: oneshot::Sender<Result<SessionId, SessionError>>,
    },
    /// Fetch GitHub issues asynchronously
    FetchIssuesAsync,
    /// Generate action choices for a GitHub issue
    GenerateIssueActions {
        /// Issue number to generate actions for
        issue_number: u32,
    },
}

/// Events emitted by `SessionManager`
#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// Session created
    Created {
        /// New session ID
        id: SessionId,
        /// Branch name (if worktree was created)
        branch: Option<String>,
        /// Auto-input steps to execute (handled by `TuiApp`)
        auto_input: Vec<AutoInputStep>,
    },
    /// Output received from session
    Output {
        /// Source session
        id: SessionId,
        /// Output data
        data: Vec<u8>,
    },
    /// Terminal title changed (OSC sequence detected)
    TitleChanged {
        /// Source session
        id: SessionId,
        /// New title
        title: String,
    },
    /// Session terminated
    Terminated {
        /// Terminated session
        id: SessionId,
        /// Exit code if available
        exit_code: Option<i32>,
    },
    /// Error occurred
    Error {
        /// Source session
        id: SessionId,
        /// Error message
        error: String,
    },
    /// Worktrees refreshed (async fetch completed)
    WorktreesRefreshed {
        /// Updated worktree list
        worktrees: Vec<crate::worktree::WorktreeInfo>,
    },
    /// Worktree deleted (async delete completed)
    WorktreeDeleted {
        /// Path of the deleted worktree
        path: PathBuf,
        /// Result of the delete operation
        result: Result<(), String>,
    },
    /// Worktree pulled (async pull completed)
    WorktreePulled {
        /// Path of the pulled worktree
        path: PathBuf,
        /// Result of the pull operation (includes updated git status on success)
        result: Result<crate::worktree::GitWorktreeStatus, String>,
    },
    /// Hook event received from Claude Code
    HookReceived {
        /// Hook event
        event: crate::hooks::HookEvent,
    },
    /// GitHub issues fetched
    IssuesFetched {
        /// Fetched issues (or error message)
        result: Result<Vec<crate::github::GitHubIssue>, String>,
    },
    /// Single issue fetched (phase 1 of issue loading)
    IssueFetched {
        /// Issue number
        issue_number: u32,
    },
    /// Action choices generated for a GitHub issue
    IssueActionsFetched {
        /// Issue number
        issue_number: u32,
        /// Generated action choices (or error message)
        result: Result<Vec<crate::github::ActionChoice>, String>,
    },
}

/// Internal session state
struct SessionState<W> {
    session: Session,
    writer: Option<W>,
    child: Arc<Mutex<Option<Box<dyn PtyChild>>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

/// Central session orchestrator
pub struct SessionManager<
    P: PtyHandle,
    W: WorktreeManager,
    G: GitHubClient = crate::github::NativeGitHubClient,
> {
    sessions: HashMap<SessionId, SessionState<P::Writer>>,
    max_sessions: usize,
    pty: Arc<P>,
    worktree: Option<Arc<W>>,
    auto_cleanup: bool,
    pull_strategy: PullStrategy,
    event_tx: mpsc::Sender<SessionEvent>,
    /// Socket path for hooks IPC (None = hooks disabled)
    socket_path: Option<PathBuf>,
    /// GitHub client for issue operations
    github_client: Arc<G>,
}

impl<P: PtyHandle + 'static, W: WorktreeManager + 'static, G: GitHubClient + 'static>
    SessionManager<P, W, G>
{
    /// Create new session manager
    #[must_use]
    pub fn new(
        max_sessions: usize,
        pty: P,
        worktree: Option<W>,
        auto_cleanup: bool,
        pull_strategy: PullStrategy,
        event_tx: mpsc::Sender<SessionEvent>,
        github_client: G,
    ) -> Self {
        Self {
            sessions: HashMap::new(),
            max_sessions,
            pty: Arc::new(pty),
            worktree: worktree.map(Arc::new),
            auto_cleanup,
            pull_strategy,
            event_tx,
            socket_path: None,
            github_client: Arc::new(github_client),
        }
    }

    /// Set socket path for hooks IPC
    pub fn set_socket_path(&mut self, path: PathBuf) {
        self.socket_path = Some(path);
    }

    /// Run main event loop
    #[allow(clippy::too_many_lines)]
    pub async fn run(mut self, mut command_rx: mpsc::Receiver<SessionCommand>) {
        while let Some(cmd) = command_rx.recv().await {
            match cmd {
                SessionCommand::Create {
                    cmd,
                    args,
                    cwd,
                    branch_name,
                    rows,
                    cols,
                    response_tx,
                } => {
                    let result = self
                        .handle_create(cmd, args, cwd, branch_name, rows, cols)
                        .await;
                    let _ = response_tx.send(result);
                }
                SessionCommand::Terminate { id, response_tx } => {
                    let result = self.handle_terminate(id);
                    let _ = response_tx.send(result);
                }
                SessionCommand::SendInput { id, data } => {
                    self.handle_input(id, &data);
                }
                SessionCommand::Resize { id, rows, cols } => {
                    self.handle_resize(id, rows, cols);
                }
                SessionCommand::List { response_tx } => {
                    let sessions: Vec<Session> =
                        self.sessions.values().map(|s| s.session.clone()).collect();
                    let _ = response_tx.send(sessions);
                }
                SessionCommand::CreateFromWorktree {
                    worktree_path,
                    cmd,
                    args,
                    rows,
                    cols,
                    response_tx,
                } => {
                    let result = self
                        .handle_create_from_worktree(worktree_path, cmd, args, rows, cols)
                        .await;
                    let _ = response_tx.send(result);
                }
                SessionCommand::ListWorktrees { response_tx } => {
                    let worktrees = self.handle_list_worktrees();
                    let _ = response_tx.send(worktrees);
                }
                SessionCommand::DeleteWorktree { path, response_tx } => {
                    let result = self.handle_delete_worktree(&path);
                    let _ = response_tx.send(result);
                }
                SessionCommand::PullWorktree { path, response_tx } => {
                    let result = self.handle_pull_worktree(&path);
                    let _ = response_tx.send(result);
                }
                SessionCommand::FetchWorktree { path, response_tx } => {
                    let result = self.handle_fetch_worktree(&path);
                    let _ = response_tx.send(result);
                }
                SessionCommand::GetWorktreeStatus { path, response_tx } => {
                    let result = self.handle_get_worktree_status(&path);
                    let _ = response_tx.send(result);
                }
                SessionCommand::RefreshWorktreesAsync => {
                    self.handle_refresh_worktrees_async();
                }
                SessionCommand::DeleteWorktreeAsync { path } => {
                    self.handle_delete_worktree_async(&path);
                }
                SessionCommand::PullWorktreeAsync { path } => {
                    self.handle_pull_worktree_async(&path);
                }
                SessionCommand::CloseSession { id, response_tx } => {
                    let result = self.handle_close_session(id);
                    let _ = response_tx.send(result);
                }
                SessionCommand::CreateWithAutoInput {
                    cmd,
                    args,
                    cwd,
                    branch_name,
                    rows,
                    cols,
                    auto_input,
                    response_tx,
                } => {
                    let result = self
                        .handle_create_with_auto_input(
                            cmd,
                            args,
                            cwd,
                            branch_name,
                            rows,
                            cols,
                            auto_input,
                        )
                        .await;
                    let _ = response_tx.send(result);
                }
                SessionCommand::FetchIssuesAsync => {
                    self.handle_fetch_issues_async();
                }
                SessionCommand::GenerateIssueActions { issue_number } => {
                    self.handle_generate_issue_actions(issue_number);
                }
            }
        }
    }

    fn handle_fetch_issues_async(&self) {
        let event_tx = self.event_tx.clone();
        let client = self.github_client.clone();
        tokio::spawn(async move {
            let result = client.fetch_issues().await.map_err(|e| e.to_string());
            let _ = event_tx.send(SessionEvent::IssuesFetched { result }).await;
        });
    }

    fn handle_generate_issue_actions(&self, issue_number: u32) {
        let event_tx = self.event_tx.clone();
        let client = self.github_client.clone();
        tokio::spawn(async move {
            // Phase 1: Fetch issue
            let issue = match client.fetch_issue(issue_number).await {
                Ok(issue) => issue,
                Err(e) => {
                    let _ = event_tx
                        .send(SessionEvent::IssueActionsFetched {
                            issue_number,
                            result: Err(e.to_string()),
                        })
                        .await;
                    return;
                }
            };

            // Notify phase 1 complete
            let _ = event_tx
                .send(SessionEvent::IssueFetched { issue_number })
                .await;

            // Phase 2: Generate action choices
            let result = client
                .generate_choices(&issue)
                .await
                .map_err(|e| e.to_string());

            let _ = event_tx
                .send(SessionEvent::IssueActionsFetched {
                    issue_number,
                    result,
                })
                .await;
        });
    }

    fn handle_list_worktrees(&self) -> Vec<crate::worktree::WorktreeInfo> {
        if let Some(ref wt) = self.worktree {
            wt.list_worktrees().unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    fn handle_delete_worktree(&self, path: &Path) -> Result<(), SessionError> {
        let wt = self
            .worktree
            .as_ref()
            .ok_or(SessionError::WorktreeNotConfigured)?;
        wt.remove_worktree(path).map_err(SessionError::Worktree)
    }

    fn handle_pull_worktree(&self, path: &Path) -> Result<(), SessionError> {
        let wt = self
            .worktree
            .as_ref()
            .ok_or(SessionError::WorktreeNotConfigured)?;
        wt.git_pull(path, self.pull_strategy)
            .map_err(SessionError::Worktree)
    }

    fn handle_fetch_worktree(&self, path: &Path) -> Result<(), SessionError> {
        let wt = self
            .worktree
            .as_ref()
            .ok_or(SessionError::WorktreeNotConfigured)?;
        wt.git_fetch(path).map_err(SessionError::Worktree)
    }

    fn handle_get_worktree_status(
        &self,
        path: &Path,
    ) -> Result<crate::worktree::GitWorktreeStatus, SessionError> {
        let wt = self
            .worktree
            .as_ref()
            .ok_or(SessionError::WorktreeNotConfigured)?;
        wt.get_status(path).map_err(SessionError::Worktree)
    }

    /// Refresh worktrees async: fetch once, then update status
    ///
    /// Spawns blocking I/O (git fetch) in separate thread to avoid blocking
    /// the manager run loop. This allows parallel execution with other async
    /// operations like `FetchIssuesAsync`.
    fn handle_refresh_worktrees_async(&self) {
        let worktree = self.worktree.clone();
        let event_tx = self.event_tx.clone();

        tokio::spawn(async move {
            let updated = tokio::task::spawn_blocking(move || {
                let Some(wt) = worktree else {
                    return Vec::new();
                };
                let worktrees = wt.list_worktrees().unwrap_or_default();

                // Fetch ONCE (all worktrees share same .git)
                if let Some(first) = worktrees.first() {
                    let _ = wt.git_fetch(&first.path);
                }

                // Get updated status for each worktree
                worktrees
                    .into_iter()
                    .map(|mut info| {
                        if let Ok(status) = wt.get_status(&info.path) {
                            info.status = status;
                        }
                        info
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();

            let _ = event_tx
                .send(SessionEvent::WorktreesRefreshed { worktrees: updated })
                .await;
        });
    }

    fn handle_delete_worktree_async(&self, path: &Path) {
        let result = self.handle_delete_worktree(path).map_err(|e| e.to_string());
        let _ = self.event_tx.try_send(SessionEvent::WorktreeDeleted {
            path: path.to_path_buf(),
            result,
        });
    }

    fn handle_pull_worktree_async(&self, path: &Path) {
        let result = self.handle_pull_worktree(path).and_then(|()| {
            self.worktree
                .as_ref()
                .ok_or(SessionError::WorktreeNotConfigured)?
                .get_status(path)
                .map_err(SessionError::Worktree)
        });
        let _ = self.event_tx.try_send(SessionEvent::WorktreePulled {
            path: path.to_path_buf(),
            result: result.map_err(|e| e.to_string()),
        });
    }

    async fn handle_create(
        &mut self,
        cmd: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
        branch_name: Option<String>,
        rows: u16,
        cols: u16,
    ) -> Result<SessionId, SessionError> {
        // Check session limit
        if self.sessions.len() >= self.max_sessions {
            return Err(SessionError::LimitReached {
                max: self.max_sessions,
            });
        }

        // Create session
        let mut session = Session::new(&cmd);
        let id = session.id;

        // Determine working directory, worktree path, and branch name
        let (cwd, worktree_path, branch) = if let Some(explicit_cwd) = cwd {
            // Explicit cwd override (no worktree tracking)
            (Some(explicit_cwd), None, None)
        } else if let Some(ref wt) = self.worktree {
            // Create worktree and use its path
            match wt.create_worktree(branch_name.as_deref()) {
                Ok((path, branch)) => (Some(path.clone()), Some(path), Some(branch)),
                Err(e) => {
                    return Err(SessionError::Worktree(e));
                }
            }
        } else {
            (std::env::current_dir().ok(), None, None)
        };

        // Track worktree path for cleanup
        session.worktree_path.clone_from(&worktree_path);

        // Build environment variables for hooks
        let mut env = HashMap::new();
        env.insert("JINBA_SESSION_ID".to_string(), id.to_string());
        if let Some(ref socket_path) = self.socket_path {
            env.insert(
                "JINBA_SOCKET_PATH".to_string(),
                socket_path.display().to_string(),
            );
        }

        // Spawn PTY
        let config = PtyConfig {
            rows,
            cols,
            cmd,
            args,
            cwd,
            env,
        };

        let (reader, writer, child) = self.pty.spawn(&config).map_err(SessionError::PtyCreation)?;

        session.status = SessionStatus::Running;

        // Create shutdown channel
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        // Wrap child in Arc<Mutex> for sharing with reader thread
        let child = Arc::new(Mutex::new(Some(child)));

        // Store session state
        self.sessions.insert(
            id,
            SessionState {
                session,
                writer: Some(writer),
                child: Arc::clone(&child),
                shutdown_tx: Some(shutdown_tx),
            },
        );

        // Spawn reader thread
        let event_tx = self.event_tx.clone();
        Self::reader_task(id, reader, event_tx, shutdown_rx, child);

        // Emit created event
        let _ = self
            .event_tx
            .send(SessionEvent::Created {
                id,
                branch,
                auto_input: Vec::new(),
            })
            .await;

        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_create_with_auto_input(
        &mut self,
        cmd: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
        branch_name: Option<String>,
        rows: u16,
        cols: u16,
        auto_input: Vec<AutoInputStep>,
    ) -> Result<SessionId, SessionError> {
        // Check session limit
        if self.sessions.len() >= self.max_sessions {
            return Err(SessionError::LimitReached {
                max: self.max_sessions,
            });
        }

        // Create session
        let mut session = Session::new(&cmd);
        let id = session.id;

        // Determine working directory, worktree path, and branch name
        let (cwd, worktree_path, branch) = if let Some(explicit_cwd) = cwd {
            (Some(explicit_cwd), None, None)
        } else if let Some(ref wt) = self.worktree {
            match wt.create_worktree(branch_name.as_deref()) {
                Ok((path, branch)) => (Some(path.clone()), Some(path), Some(branch)),
                Err(e) => {
                    return Err(SessionError::Worktree(e));
                }
            }
        } else {
            (std::env::current_dir().ok(), None, None)
        };

        session.worktree_path.clone_from(&worktree_path);

        // Build environment variables for hooks
        let mut env = HashMap::new();
        env.insert("JINBA_SESSION_ID".to_string(), id.to_string());
        if let Some(ref socket_path) = self.socket_path {
            env.insert(
                "JINBA_SOCKET_PATH".to_string(),
                socket_path.display().to_string(),
            );
        }

        // Spawn PTY
        let config = PtyConfig {
            rows,
            cols,
            cmd,
            args,
            cwd,
            env,
        };

        let (reader, writer, child) = self.pty.spawn(&config).map_err(SessionError::PtyCreation)?;

        session.status = SessionStatus::Running;

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let child = Arc::new(Mutex::new(Some(child)));

        self.sessions.insert(
            id,
            SessionState {
                session,
                writer: Some(writer),
                child: Arc::clone(&child),
                shutdown_tx: Some(shutdown_tx),
            },
        );

        let event_tx = self.event_tx.clone();
        Self::reader_task(id, reader, event_tx, shutdown_rx, child);

        // Emit created event with auto_input for TuiApp to handle
        let _ = self
            .event_tx
            .send(SessionEvent::Created {
                id,
                branch,
                auto_input,
            })
            .await;

        Ok(id)
    }

    async fn handle_create_from_worktree(
        &mut self,
        worktree_path: PathBuf,
        cmd: String,
        args: Vec<String>,
        rows: u16,
        cols: u16,
    ) -> Result<SessionId, SessionError> {
        // Check session limit
        if self.sessions.len() >= self.max_sessions {
            return Err(SessionError::LimitReached {
                max: self.max_sessions,
            });
        }

        // Validate worktree path exists
        if !worktree_path.exists() {
            return Err(SessionError::WorktreeNotFound {
                path: worktree_path,
            });
        }

        // Get branch name from worktree info
        let branch = self.worktree.as_ref().and_then(|wt| {
            wt.list_worktrees().ok().and_then(|list| {
                list.into_iter()
                    .find(|info| info.path == worktree_path)
                    .map(|info| info.branch)
            })
        });

        // Create session with new ID
        let mut session = Session::new(&cmd);
        let id = session.id;

        // Track worktree path for cleanup
        session.worktree_path = Some(worktree_path.clone());

        // Build environment variables for hooks
        let mut env = HashMap::new();
        env.insert("JINBA_SESSION_ID".to_string(), id.to_string());
        if let Some(ref socket_path) = self.socket_path {
            env.insert(
                "JINBA_SOCKET_PATH".to_string(),
                socket_path.display().to_string(),
            );
        }

        // Spawn PTY with worktree as cwd
        let config = PtyConfig {
            rows,
            cols,
            cmd,
            args,
            cwd: Some(worktree_path),
            env,
        };

        let (reader, writer, child) = self.pty.spawn(&config).map_err(SessionError::PtyCreation)?;

        session.status = SessionStatus::Running;

        // Create shutdown channel
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        // Wrap child in Arc<Mutex> for sharing with reader thread
        let child = Arc::new(Mutex::new(Some(child)));

        // Store session state
        self.sessions.insert(
            id,
            SessionState {
                session,
                writer: Some(writer),
                child: Arc::clone(&child),
                shutdown_tx: Some(shutdown_tx),
            },
        );

        // Spawn reader thread
        let event_tx = self.event_tx.clone();
        Self::reader_task(id, reader, event_tx, shutdown_rx, child);

        // Emit created event
        let _ = self
            .event_tx
            .send(SessionEvent::Created {
                id,
                branch,
                auto_input: Vec::new(),
            })
            .await;

        Ok(id)
    }

    fn handle_terminate(&mut self, id: SessionId) -> Result<(), SessionError> {
        let state = self
            .sessions
            .get_mut(&id)
            .ok_or_else(|| SessionError::NotFound { id: id.to_string() })?;

        // Kill child process
        if let Ok(mut guard) = state.child.lock()
            && let Some(ref mut child) = *guard
        {
            let _ = child.kill();
        }

        // Signal reader task to shutdown
        if let Some(shutdown_tx) = state.shutdown_tx.take() {
            let _ = shutdown_tx.send(());
        }

        // Cleanup worktree if enabled (using stored path)
        if self.auto_cleanup
            && let Some(ref wt) = self.worktree
            && let Some(ref path) = state.session.worktree_path
            && let Err(e) = wt.remove_worktree(path)
        {
            tracing::warn!("Failed to remove worktree: {e}");
        }

        // Remove session
        self.sessions.remove(&id);

        Ok(())
    }

    /// Close terminated session (remove from manager)
    ///
    /// Unlike `handle_terminate`, this assumes the process has already exited.
    /// Worktree is preserved for later use.
    fn handle_close_session(&mut self, id: SessionId) -> Result<Option<PathBuf>, SessionError> {
        let state = self
            .sessions
            .get(&id)
            .ok_or_else(|| SessionError::NotFound { id: id.to_string() })?;

        let worktree_path = state.session.worktree_path.clone();
        self.sessions.remove(&id);

        Ok(worktree_path)
    }

    fn handle_input(&mut self, id: SessionId, data: &[u8]) {
        if let Some(state) = self.sessions.get_mut(&id)
            && let Some(ref mut writer) = state.writer
        {
            use std::io::Write;
            let _ = writer.write_all(data);
            let _ = writer.flush();
        }
    }

    fn handle_resize(&mut self, id: SessionId, rows: u16, cols: u16) {
        if let Some(state) = self.sessions.get(&id)
            && let Ok(mut guard) = state.child.lock()
            && let Some(ref mut child) = *guard
        {
            let _ = child.resize(rows, cols);
        }
    }

    fn reader_task<R: std::io::Read + Send + 'static>(
        id: SessionId,
        reader: R,
        event_tx: mpsc::Sender<SessionEvent>,
        shutdown_rx: oneshot::Receiver<()>,
        child: Arc<Mutex<Option<Box<dyn PtyChild>>>>,
    ) {
        std::thread::spawn(move || {
            Self::reader_thread(id, reader, event_tx, shutdown_rx, child);
        });
    }

    #[allow(clippy::needless_pass_by_value)]
    fn reader_thread<R: std::io::Read>(
        id: SessionId,
        mut reader: R,
        event_tx: mpsc::Sender<SessionEvent>,
        mut shutdown_rx: oneshot::Receiver<()>,
        child: Arc<Mutex<Option<Box<dyn PtyChild>>>>,
    ) {
        let mut buf = [0u8; 4096];
        let mut osc_parser = OscParser::new();

        loop {
            // Check shutdown (non-blocking)
            if shutdown_rx.try_recv().is_ok() {
                break;
            }

            match reader.read(&mut buf) {
                Ok(0) => {
                    // EOF - get exit code from child process
                    let exit_code = child
                        .lock()
                        .ok()
                        .and_then(|mut guard| guard.as_mut()?.try_wait().ok().flatten());
                    let _ = event_tx.blocking_send(SessionEvent::Terminated { id, exit_code });
                    break;
                }
                Ok(n) => {
                    let data = buf[..n].to_vec();

                    // Parse OSC sequences for title changes
                    for result in osc_parser.feed_slice(&data) {
                        let crate::session::osc::OscResult::Title(title) = result;
                        let _ = event_tx.blocking_send(SessionEvent::TitleChanged { id, title });
                    }

                    // Send output event
                    let _ = event_tx.blocking_send(SessionEvent::Output { id, data });
                }
                Err(_) => {
                    // I/O error - get exit code if available
                    let exit_code = child
                        .lock()
                        .ok()
                        .and_then(|mut guard| guard.as_mut()?.try_wait().ok().flatten());
                    let _ = event_tx.blocking_send(SessionEvent::Terminated { id, exit_code });
                    break;
                }
            }
        }
    }

    /// Get session count
    #[must_use]
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::github::mock::MockGitHubClient;
    use crate::session::pty::mock::MockPty;
    use crate::worktree::mock::MockWorktreeManager;

    type TestManager = SessionManager<MockPty, MockWorktreeManager, MockGitHubClient>;

    fn create_test_manager(pty: MockPty, event_tx: mpsc::Sender<SessionEvent>) -> TestManager {
        SessionManager::new(
            10,
            pty,
            None,
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        )
    }

    fn create_test_manager_with_limit(
        max: usize,
        pty: MockPty,
        event_tx: mpsc::Sender<SessionEvent>,
    ) -> TestManager {
        SessionManager::new(
            max,
            pty,
            None,
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        )
    }

    fn create_test_manager_with_worktree(
        pty: MockPty,
        worktree: MockWorktreeManager,
        event_tx: mpsc::Sender<SessionEvent>,
    ) -> TestManager {
        SessionManager::new(
            10,
            pty,
            Some(worktree),
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        )
    }

    #[tokio::test]
    async fn create_session_success() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        // Spawn manager
        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());

        // Check for created event (may receive other events first)
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if matches!(event, SessionEvent::Created { .. }) {
                    return true;
                }
            }
            false
        })
        .await;

        assert!(matches!(timeout, Ok(true)));
    }

    #[tokio::test]
    async fn create_exceeds_limit() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager_with_limit(1, pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create first session (should succeed)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test1".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        assert!(response_rx.await.expect("response failed").is_ok());

        // Create second session (should fail)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test2".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::LimitReached { max: 1 })));
    }

    #[tokio::test]
    async fn terminate_removes_session() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Terminate session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Terminate { id, response_tx })
            .await
            .expect("send failed");
        assert!(response_rx.await.expect("response failed").is_ok());

        // List sessions (should be empty)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::List { response_tx })
            .await
            .expect("send failed");
        let sessions = response_rx.await.expect("response failed");
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn terminate_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Try to terminate non-existent session
        let fake_id = SessionId::new_v4();
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Terminate {
                id: fake_id,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::NotFound { .. })));
    }

    #[tokio::test]
    async fn input_forwarded() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let pty_clone = pty.clone();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Send input
        cmd_tx
            .send(SessionCommand::SendInput {
                id,
                data: b"hello".to_vec(),
            })
            .await
            .expect("send failed");

        // Give time for input to be processed
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

        // Verify input was captured
        assert_eq!(pty_clone.captured_input(), b"hello");
    }

    #[tokio::test]
    async fn list_sessions() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create two sessions
        for name in ["session1", "session2"] {
            let (response_tx, response_rx) = oneshot::channel();
            cmd_tx
                .send(SessionCommand::Create {
                    cmd: name.to_string(),
                    args: vec![],
                    cwd: None,
                    branch_name: None,
                    rows: 24,
                    cols: 80,
                    response_tx,
                })
                .await
                .expect("send failed");
            response_rx
                .await
                .expect("response failed")
                .expect("create failed");
        }

        // List sessions
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::List { response_tx })
            .await
            .expect("send failed");
        let sessions = response_rx.await.expect("response failed");
        assert_eq!(sessions.len(), 2);
    }

    #[tokio::test]
    async fn resize_session() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let pty_clone = pty.clone();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Resize session
        cmd_tx
            .send(SessionCommand::Resize {
                id,
                rows: 50,
                cols: 120,
            })
            .await
            .expect("send failed");

        // Give time for resize to be processed
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

        assert_eq!(pty_clone.current_size(), (50, 120));
    }

    #[tokio::test]
    async fn output_generates_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let pty_clone = pty.clone();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Inject output
        pty_clone.inject_output(b"Hello, World!");

        // Wait for output event (skip other events)
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::Output { id: event_id, data } = event {
                    assert_eq!(event_id, id);
                    assert_eq!(data, b"Hello, World!");
                    return true;
                }
            }
            false
        })
        .await;

        assert!(matches!(timeout, Ok(true)));
    }

    #[tokio::test]
    async fn title_change_generates_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let pty_clone = pty.clone();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Consume created event
        let _ = event_rx.recv().await;

        // Inject OSC title sequence
        pty_clone.inject_output(b"\x1b]0;New Title\x07");

        // Wait for title changed event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            loop {
                if let Some(event @ SessionEvent::TitleChanged { .. }) = event_rx.recv().await {
                    return event;
                }
            }
        })
        .await;

        if let Ok(event) = timeout {
            match event {
                SessionEvent::TitleChanged {
                    id: event_id,
                    title,
                } => {
                    assert_eq!(event_id, id);
                    assert_eq!(title, "New Title");
                }
                _ => panic!("Expected TitleChanged event"),
            }
        }
    }

    #[tokio::test]
    async fn input_to_nonexistent_session() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Send input to non-existent session (should not panic)
        let fake_id = SessionId::new_v4();
        cmd_tx
            .send(SessionCommand::SendInput {
                id: fake_id,
                data: b"hello".to_vec(),
            })
            .await
            .expect("send failed");

        // Give time for processing
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn resize_nonexistent_session() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Resize non-existent session (should not panic)
        let fake_id = SessionId::new_v4();
        cmd_tx
            .send(SessionCommand::Resize {
                id: fake_id,
                rows: 50,
                cols: 120,
            })
            .await
            .expect("send failed");

        // Give time for processing
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn create_from_worktree_path_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = SessionManager::new(
            10,
            pty,
            Some(wt),
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        );

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateFromWorktree {
                worktree_path: PathBuf::from("/nonexistent/path"),
                cmd: "test".to_string(),
                args: vec![],
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::WorktreeNotFound { .. })));
    }

    #[tokio::test]
    async fn create_from_worktree_success() {
        use std::fs;

        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        // Create temp directory for worktree
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let worktree_path = temp_dir.path().join("my-worktree");
        fs::create_dir_all(&worktree_path).expect("failed to create worktree dir");

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = SessionManager::new(
            10,
            pty,
            Some(wt),
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        );

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateFromWorktree {
                worktree_path: worktree_path.clone(),
                cmd: "test".to_string(),
                args: vec![],
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
        let returned_id = result.unwrap();

        // Check for created event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::Created { id, .. } = event {
                    return Some(id);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(id)) if id == returned_id));
    }

    #[tokio::test]
    async fn create_from_worktree_exceeds_limit() {
        use std::fs;

        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        // Create temp directories for worktrees
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let worktree_path1 = temp_dir.path().join("worktree1");
        let worktree_path2 = temp_dir.path().join("worktree2");
        fs::create_dir_all(&worktree_path1).expect("failed to create worktree dir");
        fs::create_dir_all(&worktree_path2).expect("failed to create worktree dir");

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Limit to 1 session
        let manager = SessionManager::new(
            1,
            pty,
            Some(wt),
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        );

        tokio::spawn(manager.run(cmd_rx));

        // First creation should succeed
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateFromWorktree {
                worktree_path: worktree_path1,
                cmd: "test".to_string(),
                args: vec![],
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        assert!(response_rx.await.expect("response failed").is_ok());

        // Second creation should fail due to limit
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateFromWorktree {
                worktree_path: worktree_path2,
                cmd: "test".to_string(),
                args: vec![],
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::LimitReached { max: 1 })));
    }

    #[tokio::test]
    async fn delete_worktree_success() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create a worktree entry
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::DeleteWorktree {
                path: worktree_path,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn delete_worktree_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::DeleteWorktree {
                path: PathBuf::from("/nonexistent/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn delete_worktree_no_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::DeleteWorktree {
                path: PathBuf::from("/any/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::WorktreeNotConfigured)));
    }

    #[tokio::test]
    async fn pull_worktree_success() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create a worktree entry
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::PullWorktree {
                path: worktree_path,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn pull_worktree_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::PullWorktree {
                path: PathBuf::from("/nonexistent/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn pull_worktree_no_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::PullWorktree {
                path: PathBuf::from("/any/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::WorktreeNotConfigured)));
    }

    #[tokio::test]
    async fn list_worktrees_with_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create worktrees
        wt.create_worktree(Some("branch1"))
            .expect("create worktree");
        wt.create_worktree(Some("branch2"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::ListWorktrees { response_tx })
            .await
            .expect("send failed");

        let worktrees = response_rx.await.expect("response failed");
        assert_eq!(worktrees.len(), 2);
    }

    #[tokio::test]
    async fn list_worktrees_no_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::ListWorktrees { response_tx })
            .await
            .expect("send failed");

        let worktrees = response_rx.await.expect("response failed");
        assert!(worktrees.is_empty());
    }

    #[tokio::test]
    async fn terminate_with_auto_cleanup() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Enable auto_cleanup
        let manager = SessionManager::new(
            10,
            pty,
            Some(wt),
            true, // auto_cleanup = true
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        );

        tokio::spawn(manager.run(cmd_rx));

        // Create session (this will create a worktree)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: Some("test-branch".to_string()),
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Terminate (should auto-cleanup worktree)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Terminate { id, response_tx })
            .await
            .expect("send failed");
        assert!(response_rx.await.expect("response failed").is_ok());

        // List sessions (should be empty after terminate)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::List { response_tx })
            .await
            .expect("send failed");
        let sessions = response_rx.await.expect("response failed");
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn create_with_worktree_manager() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session with branch name
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: Some("feature/test".to_string()),
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());

        // Check for created event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if matches!(event, SessionEvent::Created { .. }) {
                    return true;
                }
            }
            false
        })
        .await;

        assert!(matches!(timeout, Ok(true)));
    }

    #[tokio::test]
    async fn fetch_worktree_success() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create a worktree entry
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::FetchWorktree {
                path: worktree_path,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn fetch_worktree_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::FetchWorktree {
                path: PathBuf::from("/nonexistent/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn fetch_worktree_no_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::FetchWorktree {
                path: PathBuf::from("/any/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::WorktreeNotConfigured)));
    }

    #[tokio::test]
    async fn get_worktree_status_success() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create a worktree entry
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::GetWorktreeStatus {
                path: worktree_path,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
        let status = result.unwrap();
        // MockWorktreeManager returns default status
        assert!(!status.dirty);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
    }

    #[tokio::test]
    async fn get_worktree_status_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::GetWorktreeStatus {
                path: PathBuf::from("/nonexistent/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn get_worktree_status_no_manager() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::GetWorktreeStatus {
                path: PathBuf::from("/any/path"),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::WorktreeNotConfigured)));
    }

    #[test]
    fn session_count() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let pty = MockPty::new();
        let manager: TestManager = create_test_manager(pty, event_tx);
        assert_eq!(manager.session_count(), 0);
    }

    #[tokio::test]
    async fn close_session_removes_session() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Close session
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CloseSession { id, response_tx })
            .await
            .expect("send failed");
        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());

        // List sessions (should be empty)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::List { response_tx })
            .await
            .expect("send failed");
        let sessions = response_rx.await.expect("response failed");
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn close_session_not_found() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Close non-existent session
        let fake_id = SessionId::new_v4();
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CloseSession {
                id: fake_id,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::NotFound { .. })));
    }

    #[tokio::test]
    async fn close_session_preserves_worktree() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = SessionManager::new(
            10,
            pty,
            Some(wt),
            false,
            PullStrategy::default(),
            event_tx,
            MockGitHubClient::new(),
        );

        tokio::spawn(manager.run(cmd_rx));

        // Create session with worktree
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: Some("test-branch".to_string()),
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        let id = response_rx
            .await
            .expect("response failed")
            .expect("create failed");

        // Close session (worktree preserved)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CloseSession { id, response_tx })
            .await
            .expect("send failed");
        let result = response_rx.await.expect("response failed");

        // Should return Ok with Some(path) - worktree path returned but not cleaned up
        assert!(result.is_ok());
        let worktree_path = result.unwrap();
        assert!(worktree_path.is_some());
    }

    #[tokio::test]
    async fn create_with_auto_input_success() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create session with auto-input
        let auto_input = vec![
            AutoInputStep {
                data: b"/plan\n".to_vec(),
                delay_ms: 100,
            },
            AutoInputStep {
                data: b"test prompt\n".to_vec(),
                delay_ms: 50,
            },
        ];

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateWithAutoInput {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                auto_input: auto_input.clone(),
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());
        let id = result.unwrap();

        // Check for created event with auto_input
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::Created {
                    id: event_id,
                    auto_input: event_auto_input,
                    ..
                } = event
                    && event_id == id
                {
                    return Some(event_auto_input);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(steps)) if steps.len() == 2));
    }

    #[tokio::test]
    async fn create_with_auto_input_exceeds_limit() {
        let (event_tx, _event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let manager = create_test_manager_with_limit(1, pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Create first session (should succeed)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::Create {
                cmd: "test1".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                response_tx,
            })
            .await
            .expect("send failed");
        assert!(response_rx.await.expect("response failed").is_ok());

        // Create second session with auto-input (should fail due to limit)
        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateWithAutoInput {
                cmd: "test2".to_string(),
                args: vec![],
                cwd: None,
                branch_name: None,
                rows: 24,
                cols: 80,
                auto_input: vec![AutoInputStep {
                    data: b"test\n".to_vec(),
                    delay_ms: 0,
                }],
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(matches!(result, Err(SessionError::LimitReached { max: 1 })));
    }

    #[tokio::test]
    async fn create_with_auto_input_with_worktree() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        let auto_input = vec![AutoInputStep {
            data: b"hello\n".to_vec(),
            delay_ms: 0,
        }];

        let (response_tx, response_rx) = oneshot::channel();
        cmd_tx
            .send(SessionCommand::CreateWithAutoInput {
                cmd: "test".to_string(),
                args: vec![],
                cwd: None,
                branch_name: Some("feature/test".to_string()),
                rows: 24,
                cols: 80,
                auto_input,
                response_tx,
            })
            .await
            .expect("send failed");

        let result = response_rx.await.expect("response failed");
        assert!(result.is_ok());

        // Check for created event with branch
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::Created { branch, .. } = event {
                    return branch;
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(_))));
    }

    // ============================================
    // GitHub Integration Tests
    // ============================================

    fn create_test_manager_with_github(
        pty: MockPty,
        github_client: MockGitHubClient,
        event_tx: mpsc::Sender<SessionEvent>,
    ) -> SessionManager<MockPty, MockWorktreeManager, MockGitHubClient> {
        SessionManager::new(
            10,
            pty,
            None,
            false,
            PullStrategy::default(),
            event_tx,
            github_client,
        )
    }

    #[tokio::test]
    async fn fetch_issues_async_sends_event() {
        use crate::github::{GitHubIssue, IssueState};

        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let github_client = MockGitHubClient::new().with_issues(vec![GitHubIssue {
            number: 42,
            title: "Test Issue".to_string(),
            body: "Test body".to_string(),
            labels: vec![],
            state: IssueState::Open,
        }]);

        let manager = create_test_manager_with_github(pty, github_client, event_tx);
        tokio::spawn(manager.run(cmd_rx));

        // Send fetch issues command
        cmd_tx
            .send(SessionCommand::FetchIssuesAsync)
            .await
            .expect("send failed");

        // Wait for IssuesFetched event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::IssuesFetched { result } = event {
                    return Some(result);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(Ok(issues))) if issues.len() == 1));
    }

    #[tokio::test]
    async fn fetch_issues_async_sends_error_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let github_client = MockGitHubClient::new().with_error("simulated error");

        let manager = create_test_manager_with_github(pty, github_client, event_tx);
        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::FetchIssuesAsync)
            .await
            .expect("send failed");

        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::IssuesFetched { result } = event {
                    return Some(result);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(Err(_)))));
    }

    #[tokio::test]
    async fn generate_issue_actions_success() {
        use crate::github::{ActionChoice, ActionType, GitHubIssue, IssueState};

        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let github_client = MockGitHubClient::new()
            .with_issues(vec![GitHubIssue {
                number: 42,
                title: "Test Issue".to_string(),
                body: "Test body".to_string(),
                labels: vec![],
                state: IssueState::Open,
            }])
            .with_choices(vec![ActionChoice {
                branch: "feat/test".to_string(),
                action: ActionType::Implement,
                prompt: "Implement #42".to_string(),
            }]);

        let manager = create_test_manager_with_github(pty, github_client, event_tx);
        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::GenerateIssueActions { issue_number: 42 })
            .await
            .expect("send failed");

        // Collect events
        let mut issue_fetched = false;
        let mut actions_result = None;

        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                match event {
                    SessionEvent::IssueFetched { issue_number } => {
                        assert_eq!(issue_number, 42);
                        issue_fetched = true;
                    }
                    SessionEvent::IssueActionsFetched {
                        issue_number,
                        result,
                    } => {
                        assert_eq!(issue_number, 42);
                        actions_result = Some(result);
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await;

        assert!(timeout.is_ok());
        assert!(issue_fetched);
        assert!(matches!(actions_result, Some(Ok(choices)) if choices.len() == 1));
    }

    #[tokio::test]
    async fn generate_issue_actions_issue_not_found() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        // No issues configured - fetch_issue will return error
        let github_client = MockGitHubClient::new();

        let manager = create_test_manager_with_github(pty, github_client, event_tx);
        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::GenerateIssueActions { issue_number: 999 })
            .await
            .expect("send failed");

        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::IssueActionsFetched {
                    issue_number,
                    result,
                } = event
                {
                    return Some((issue_number, result));
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some((999, Err(_))))));
    }

    // ============================================
    // Async Worktree Operation Tests
    // ============================================

    #[tokio::test]
    async fn refresh_worktrees_async_sends_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        // Pre-create worktrees
        wt.create_worktree(Some("branch1"))
            .expect("create worktree");
        wt.create_worktree(Some("branch2"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Send refresh command
        cmd_tx
            .send(SessionCommand::RefreshWorktreesAsync)
            .await
            .expect("send failed");

        // Wait for WorktreesRefreshed event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreesRefreshed { worktrees } = event {
                    return Some(worktrees);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(worktrees)) if worktrees.len() == 2));
    }

    #[tokio::test]
    async fn refresh_worktrees_async_no_manager() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        // No worktree manager
        let manager = create_test_manager(pty, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::RefreshWorktreesAsync)
            .await
            .expect("send failed");

        // Should receive empty worktrees
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreesRefreshed { worktrees } = event {
                    return Some(worktrees);
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some(worktrees)) if worktrees.is_empty()));
    }

    #[tokio::test]
    async fn delete_worktree_async_sends_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::DeleteWorktreeAsync {
                path: worktree_path.clone(),
            })
            .await
            .expect("send failed");

        // Wait for WorktreeDeleted event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreeDeleted { path, result } = event {
                    return Some((path, result));
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some((path, Ok(())))) if path == worktree_path));
    }

    #[tokio::test]
    async fn delete_worktree_async_error() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Delete non-existent worktree
        cmd_tx
            .send(SessionCommand::DeleteWorktreeAsync {
                path: PathBuf::from("/nonexistent/path"),
            })
            .await
            .expect("send failed");

        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreeDeleted { path, result } = event {
                    return Some((path, result));
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some((_, Err(_))))));
    }

    #[tokio::test]
    async fn pull_worktree_async_sends_event() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (worktree_path, _branch) = wt
            .create_worktree(Some("test-branch"))
            .expect("create worktree");
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        cmd_tx
            .send(SessionCommand::PullWorktreeAsync {
                path: worktree_path.clone(),
            })
            .await
            .expect("send failed");

        // Wait for WorktreePulled event
        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreePulled { path, result } = event {
                    return Some((path, result));
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some((path, Ok(_)))) if path == worktree_path));
    }

    #[tokio::test]
    async fn pull_worktree_async_error() {
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let (cmd_tx, cmd_rx) = mpsc::channel(16);

        let pty = MockPty::new();
        let wt = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager = create_test_manager_with_worktree(pty, wt, event_tx);

        tokio::spawn(manager.run(cmd_rx));

        // Pull non-existent worktree
        cmd_tx
            .send(SessionCommand::PullWorktreeAsync {
                path: PathBuf::from("/nonexistent/path"),
            })
            .await
            .expect("send failed");

        let timeout = tokio::time::timeout(tokio::time::Duration::from_millis(500), async {
            while let Some(event) = event_rx.recv().await {
                if let SessionEvent::WorktreePulled { path, result } = event {
                    return Some((path, result));
                }
            }
            None
        })
        .await;

        assert!(matches!(timeout, Ok(Some((_, Err(_))))));
    }
}
