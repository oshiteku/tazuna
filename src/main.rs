//! jinba CLI entry point
//!
//! TUI tool for managing multiple Claude Code sessions in parallel.

use std::io::{Read, Stdout, stdout};

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::sync::mpsc;

use jinba::session::{SessionEvent, SessionId};
use jinba::tui::TuiApp;
use jinba::{
    Cli, Commands, Config, HookEvent, HooksClient, HooksServer, NativePty, NativeWorktreeManager,
    SessionManager, default_socket_path, install_plugin, is_plugin_installed, plugin_path,
};

/// Guard to ensure terminal cleanup on drop
struct TerminalGuard {
    stdout: Stdout,
}

impl TerminalGuard {
    fn new() -> Result<Self> {
        enable_raw_mode()?;
        let mut stdout = stdout();
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        Ok(Self { stdout })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.stdout, LeaveAlternateScreen, DisableMouseCapture);
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Notify) => run_notify().await,
        None => run_tui().await,
    }
}

/// Run the notify subcommand
///
/// Called by Claude Code hooks. Reads JSON from stdin and sends to main process.
async fn run_notify() -> Result<()> {
    // Read JSON from stdin
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .context("failed to read from stdin")?;

    // Parse JSON payload
    let payload: serde_json::Value =
        serde_json::from_str(&input).context("failed to parse JSON from stdin")?;

    // Get session ID from environment
    let session_id_str = std::env::var("JINBA_SESSION_ID")
        .context("JINBA_SESSION_ID environment variable not set")?;
    let session_id: SessionId = session_id_str
        .parse()
        .context("failed to parse JINBA_SESSION_ID")?;

    // Create hook event
    let event =
        HookEvent::from_payload(session_id, payload).context("failed to create hook event")?;

    // Send to main process via Unix socket
    let client = HooksClient::from_env().context("failed to create hooks client")?;
    client
        .send(&event)
        .await
        .context("failed to send hook event")?;

    Ok(())
}

/// Check and prompt for plugin installation
///
/// If plugin not installed, prompts user to install.
/// Continues with warning if user declines.
fn check_plugin_status() {
    match is_plugin_installed() {
        Ok(true) => {
            // Plugin installed, continue normally
        }
        Ok(false) => {
            // Plugin not installed, prompt user
            prompt_plugin_install();
        }
        Err(e) => {
            // Error checking plugin status, warn and continue
            eprintln!("Warning: Failed to check plugin status: {e}");
            eprintln!("Hooks may not work correctly.");
        }
    }
}

/// Prompt user to install the jinba plugin
fn prompt_plugin_install() {
    eprintln!("jinba plugin not installed. Hooks will not work without it.");

    // Check if plugin path exists
    match plugin_path() {
        Ok(path) => {
            eprintln!("Plugin found at: {}", path.display());
            eprintln!();
            eprintln!("To install, run: claude /plugin install {}", path.display());
            eprintln!();
            eprint!("Install now? [y/N] ");

            let mut input = String::new();
            if std::io::stdin().read_line(&mut input).is_ok() {
                let input = input.trim().to_lowercase();
                if input == "y" || input == "yes" {
                    match install_plugin() {
                        Ok(()) => {
                            eprintln!("Plugin installed successfully.");
                        }
                        Err(e) => {
                            eprintln!("Failed to install plugin: {e}");
                            eprintln!("You can install manually later.");
                        }
                    }
                } else {
                    eprintln!("Skipping plugin installation. Hooks will be disabled.");
                }
            }
        }
        Err(e) => {
            eprintln!("Plugin not found: {e}");
            eprintln!("Hooks will be disabled.");
        }
    }
    eprintln!();
}

/// Run the TUI application
async fn run_tui() -> Result<()> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    // Check plugin installation status
    check_plugin_status();

    // Load configuration
    let config = Config::load()?;

    // Setup channels
    let (event_tx, event_rx) = mpsc::channel(256);
    let (cmd_tx, cmd_rx) = mpsc::channel(64);

    // Setup hooks IPC server
    let (hook_tx, mut hook_rx) = mpsc::channel(64);
    let socket_path = default_socket_path();
    let hooks_server =
        HooksServer::new(&socket_path, hook_tx).context("failed to create hooks server")?;
    tokio::spawn(hooks_server.run());

    // Forward hook events to session event channel
    let event_tx_clone = event_tx.clone();
    tokio::spawn(async move {
        while let Some(event) = hook_rx.recv().await {
            let _ = event_tx_clone
                .send(SessionEvent::HookReceived { event })
                .await;
        }
    });

    // Create PTY handle
    let pty = NativePty::new();

    // Create worktree manager (None if not in git repo)
    // Uses discover() to find main repo root even when started from worktree
    let worktree = NativeWorktreeManager::discover(config.worktree.clone()).ok();

    // Spawn SessionManager in background
    let mut manager = SessionManager::new(
        config.session.max_sessions,
        pty,
        worktree,
        config.worktree.auto_cleanup,
        config.worktree.pull_strategy,
        event_tx,
    );
    manager.set_socket_path(socket_path);
    tokio::spawn(manager.run(cmd_rx));

    // Setup terminal with cleanup guard
    let _guard = TerminalGuard::new()?;
    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;

    // Get initial terminal size
    let size = terminal.size()?;

    // Create TUI app
    let mut app = TuiApp::new(
        cmd_tx,
        config.session.max_sessions,
        config.notification.terminal_bell,
    );
    app.set_size(size.height.saturating_sub(2), size.width); // Account for tab bar and status bar

    // Run TUI
    let result = app.run(event_rx, &mut terminal).await;

    // Show cursor before exit
    terminal.show_cursor()?;

    result
}
