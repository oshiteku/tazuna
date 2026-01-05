//! jinba CLI entry point
//!
//! TUI tool for managing multiple Claude Code sessions in parallel.

use anyhow::Result;

fn main() -> Result<()> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    // Load configuration
    let config = jinba::Config::load()?;

    tracing::info!(max_sessions = config.session.max_sessions, "jinba starting");

    println!("jinba v{}", env!("CARGO_PKG_VERSION"));
    println!(
        "Configuration loaded from: {}",
        jinba::Config::default_path().display()
    );
    println!("Max sessions: {}", config.session.max_sessions);

    Ok(())
}
