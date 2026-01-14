# tazuna Requirements Specification

Claude Code Wrapper Tool

## 1. Overview

### 1.1 Purpose

tazuna is a TUI tool for managing multiple Claude Code sessions in parallel. It emulates terminals in the background and provides hooks-based notifications and git worktree integration.

### 1.2 Name

- Tool name: **tazuna**

### 1.3 Target Platforms

| Priority | Platform |
|----------|----------|
| Initial Scope | Linux, macOS, WSL |
| Future Support | Windows Native |

## 2. Technology Stack

| Item | Selection |
|------|-----------|
| Implementation Language | Rust (Edition 2024) |
| TUI Framework | ratatui |
| TUI Backend | crossterm |
| Terminal Emulation | portable_pty |
| Async Runtime | tokio |
| CLI Framework | clap |
| Configuration File Format | TOML |
| Log Format | Plain text |

## 3. Functional Requirements

### 3.1 Session Management

#### 3.1.1 Basic Operation

- Generate PTY using portable_pty and run Claude Code on it
- Run multiple sessions in parallel
- Maximum session count is configurable by user in configuration file

#### 3.1.2 Lifecycle

- Sessions are tied to the tazuna process (volatile)
- All sessions terminate when tazuna exits

#### 3.1.3 Session Naming

- Detect terminal title set by Claude Code (OSC sequence) and reflect it as the session name

#### 3.1.4 Claude Code Startup Options

The following options can be specified when creating a session:

- `--dangerously-skip-permissions`
- `--model`
- `--allowedTools`
- Other options supported by Claude Code

#### 3.1.5 Behavior on Abnormal Termination

- If Claude Code terminates abnormally, the session is retained in terminated state
- Send notification to user (no automatic restart)

### 3.2 git worktree Integration

#### 3.2.1 Basic Operation

1. Start tazuna at the git repository root
2. Automatically create a worktree when creating a new session
3. Start Claude Code within the created worktree

#### 3.2.2 worktree Configuration

| Item | Specification |
|------|---------------|
| Creation Location | `~/worktrees/<domain>/<user>/<repo>/<branch>/` (configurable via `base_path`, gwq-compatible) |
| Branch Naming | Default: auto-generated (e.g., `tazuna/<session-id>`), optionally user-specified |
| Termination Handling | Selectable between deletion or retention (configured or confirmed at session termination) |

#### 3.2.3 .gitignore Recommendation

Worktrees are stored outside the repository (in `~/worktrees/` by default), so no `.gitignore` entry needed.

### 3.3 UI/UX

#### 3.3.1 Display Modes

| Mode | Description |
|------|-------------|
| Tab View | Display one session fullscreen, switch with tabs |
| List Popup | Display session list as popup, select to navigate |

#### 3.3.2 Operation Methods

- Key bindings: Fixed (not customizable)
- Mouse operation: Required support (click to switch sessions, scroll, etc.)

#### 3.3.3 Theme

- Fixed (single theme)

### 3.4 Notification Features

#### 3.4.1 Notification Methods

Support the following:

| Method | Description | Implementation |
|--------|-------------|----------------|
| Terminal Bell | Audio notification | Bell character output (\x07) |
| Status Bar | Badge/indicator display within TUI | ratatui |
| External Webhook | HTTP POST to Slack, Discord, etc. | reqwest |

Note: OS notification support planned for separate issue.

#### 3.4.2 Claude Code hooks Integration

##### Supported Events

All hooks events are supported:

| Event | Description |
|-------|-------------|
| `PreToolUse` | Before tool execution |
| `PostToolUse` | After tool execution |
| `PermissionRequest` | When permission is requested |
| `Notification` | When notification occurs (`permission_prompt`, `idle_prompt`, etc.) |
| `Stop` | When main agent completes |
| `SubagentStop` | When subagent completes |
| `SessionStart` | When session starts |
| `SessionEnd` | When session ends |
| `UserPromptSubmit` | When prompt is submitted |
| `PreCompact` | Before compaction |

##### Implementation Method

1. tazuna auto-configures worktree/.claude/settings.json with hooks
2. Hooks invoke `tazuna notify` subcommand directly
3. `tazuna notify` reads stdin JSON, sends to main process via Unix socket (Linux/macOS/WSL)
4. Environment variables set per session:
   - `TAZUNA_SESSION_ID`: Session identifier
   - `TAZUNA_SOCKET_PATH`: Unix socket path

#### 3.4.3 Notification Filtering

- No filtering (notify all events)

#### 3.4.4 Behavior on Action Request

- Display popup
- Enable immediate navigation to the relevant session

#### 3.4.5 Webhook Payload Format

Simple fixed format:

```json
{
  "tool": "tazuna",
  "event": "Notification",
  "session_id": "abc123",
  "session_name": "feature-auth",
  "message": "Claude needs your permission to use Bash",
  "timestamp": "2025-01-05T12:34:56Z"
}
```

### 3.5 Logging Features

#### 3.5.1 Session Logs

- Save logs of terminated sessions to files
- Plain text format
- No history browsing feature within TUI (external reference only)

## 4. Configuration File

### 4.1 Location

```
~/.config/tazuna/config.toml
```

### 4.2 Configuration Items

```toml
# Session settings
[session]
max_sessions = 10  # Maximum concurrent sessions

# git worktree settings
[worktree]
auto_cleanup = false                    # Auto-delete on session termination
branch_prefix = "tazuna/"                # Prefix for auto-generated branches
base_path = "~/worktrees"               # Base path for worktrees (gwq-compatible, supports ~ expansion)

# Notification settings
[notification]
terminal_bell = true

[notification.webhook]
enabled = false
url = ""

# Log settings
[log]
directory = "~/.local/share/tazuna/logs"

# Claude Code default options
[claude]
default_args = []
```

## 5. Non-Functional Requirements

### 5.1 Performance

- Maintain TUI responsiveness even when running multiple sessions

### 5.2 Error Handling

- Detect abnormal termination of Claude Code and notify user
- Appropriate error messages on git worktree creation failure
- Fallback on hooks configuration failure

## 6. Key Bindings

### 6.1 Global

| Key | Action |
|-----|--------|
| `Ctrl+t` | Create new session |
| `Ctrl+w` | Terminate current session |
| `Ctrl+n` / `Ctrl+p` | Switch to next/previous session |
| `Ctrl+s` | Display workspace popup |
| `Ctrl+q` | Exit tazuna |

### 6.2 Workspace Popup

Emacs-style navigation with cross-section wrapping.

| Key | Action |
|-----|--------|
| `Ctrl+n` | Next item (wraps: BranchInput → Sessions → Worktrees → BranchInput) |
| `Ctrl+p` | Previous item (reverse wrap) |
| `Ctrl+m` | Confirm selection (Enter equivalent) |
| `Ctrl+g` | Cancel (close popup) |
| `Tab` / `Shift+Tab` | Switch section |
| `↑` / `↓` | Navigate within current section |
| `d` | Delete worktree (in Worktrees section) |
| `p` | Pull worktree (in Worktrees section) |

※ Adjustments needed to avoid conflicts with Claude Code's own key bindings

## 7. Architecture Overview

```
┌─────────────────────────────────────────────────────────┐
│                        tazuna                            │
├─────────────────────────────────────────────────────────┤
│  ┌─────────────┐  ┌─────────────┐  ┌─────────────┐     │
│  │  Session 1  │  │  Session 2  │  │  Session N  │     │
│  │ ┌─────────┐ │  │ ┌─────────┐ │  │ ┌─────────┐ │     │
│  │ │   PTY   │ │  │ │   PTY   │ │  │ │   PTY   │ │     │
│  │ │(portable│ │  │ │         │ │  │ │         │ │     │
│  │ │  _pty)  │ │  │ │         │ │  │ │         │ │     │
│  │ └────┬────┘ │  │ └────┬────┘ │  │ └────┬────┘ │     │
│  │      │      │  │      │      │  │      │      │     │
│  │ ┌────▼────┐ │  │ ┌────▼────┐ │  │ ┌────▼────┐ │     │
│  │ │ Claude  │ │  │ │ Claude  │ │  │ │ Claude  │ │     │
│  │ │  Code   │ │  │ │  Code   │ │  │ │  Code   │ │     │
│  │ └─────────┘ │  │ └─────────┘ │  │ └─────────┘ │     │
│  │      │      │  │      │      │  │      │      │     │
│  │ ┌────▼────┐ │  │ ┌────▼────┐ │  │ ┌────▼────┐ │     │
│  │ │worktree │ │  │ │worktree │ │  │ │worktree │ │     │
│  │ └─────────┘ │  │ └─────────┘ │  │ └─────────┘ │     │
│  └─────────────┘  └─────────────┘  └─────────────┘     │
│                                                         │
│  ┌─────────────────────────────────────────────────┐   │
│  │              Hooks IPC Server                    │   │
│  │              (Unix Socket)                       │   │
│  └─────────────────────────────────────────────────┘   │
│                          │                              │
│  ┌───────────────────────▼─────────────────────────┐   │
│  │              Notification Manager                │   │
│  │  ┌─────────┐ ┌─────────┐ ┌─────────────────┐    │   │
│  │  │  Bell   │ │ Status  │ │     Webhook     │    │   │
│  │  └─────────┘ └─────────┘ └─────────────────┘    │   │
│  └─────────────────────────────────────────────────┘   │
│                                                         │
│  ┌─────────────────────────────────────────────────┐   │
│  │                 TUI (ratatui)                    │   │
│  │  ┌─────────────────────────────────────────┐    │   │
│  │  │              Tab Bar                     │    │   │
│  │  ├─────────────────────────────────────────┤    │   │
│  │  │                                         │    │   │
│  │  │         Terminal View                   │    │   │
│  │  │                                         │    │   │
│  │  ├─────────────────────────────────────────┤    │   │
│  │  │           Status Bar                    │    │   │
│  │  └─────────────────────────────────────────┘    │   │
│  └─────────────────────────────────────────────────┘   │
└─────────────────────────────────────────────────────────┘
```

## 8. Terminology

| Term | Definition |
|------|------------|
| Session | Combination of one Claude Code process and its PTY |
| worktree | Working directory created by git worktree |
| hooks | Claude Code extension feature (external script integration) |

## 9. Future Extension Candidates (Out of Scope)

The following are not included in the initial scope but may be considered in the future:

- Windows native support
- OS notifications (notify-rust) - see separate issue
- Token usage visualization (real-time graphs, bar charts)
- Theme/color scheme customization
- Key binding customization
- Session grouping/tagging
- Cost (USD) display
- Token history persistence and aggregation dashboard
- Plugin/extension system
- Automatic restart on abnormal termination

## 10. Development Guidelines

### 10.1 Testing Guidelines

#### 10.1.1 Basic Guidelines

- **Unit test focused**: Design and implement with testability in mind
- **Coverage target**: 85% or higher
- **Mock strategy**: Prioritize integration tests; use trait abstraction for mocking when testing external dependencies (PTY, git, Claude Code processes, etc.) is difficult

#### 10.1.2 Types of Tests

| Type | Target | Priority |
|------|--------|----------|
| Unit Tests | Functions and structs in each module | High |
| Integration Tests | PTY, git worktree, hooks IPC | Medium |
| E2E Tests | Future consideration | Low |

### 10.2 Architecture

#### 10.2.1 Async Processing Pattern

Adopt channel-based message passing (`tokio::mpsc`, etc.):

```
┌──────────────┐     mpsc      ┌─────────────────┐
│  Session 1   │──────────────▶│                 │
├──────────────┤               │ SessionManager  │
│  Session 2   │──────────────▶│  (Central       │
├──────────────┤               │   Control)      │
│  Session N   │──────────────▶│                 │
└──────────────┘               └────────┬────────┘
                                        │
                    ┌───────────────────┼───────────────────┐
                    ▼                   ▼                   ▼
               ┌────────┐         ┌──────────┐       ┌──────────┐
               │  TUI   │         │ Notifier │       │  Hooks   │
               └────────┘         └──────────┘       └──────────┘
```

**Reasons for Adoption:**

- Self-contained with tokio standard features, no additional external dependencies
- Natural to make each session an independent task communicating with central SessionManager via channels
- Aligns with unit test focused policy (channels are easy to mock)

#### 10.2.2 Module Structure

Single crate with module division:

```
tazuna/
├── Cargo.toml
├── src/
│   ├── main.rs           # Entry point (CLI dispatch)
│   ├── cli.rs            # CLI definitions (clap)
│   ├── config/           # Configuration file loading
│   ├── session/          # Session management
│   │   ├── mod.rs
│   │   ├── manager.rs    # SessionManager
│   │   └── pty.rs        # PTY operations
│   ├── worktree/         # git worktree integration
│   ├── hooks/            # Claude Code hooks integration
│   │   ├── mod.rs
│   │   ├── ipc.rs        # Unix Socket server/client
│   │   └── settings.rs   # settings.json configuration
│   ├── notification/     # Notification features
│   │   ├── mod.rs
│   │   ├── webhook.rs    # HTTP webhook
│   │   └── bell.rs       # Terminal bell
│   ├── tui/              # TUI related
│   │   ├── mod.rs
│   │   ├── app.rs        # TUI application
│   │   ├── tabs.rs       # Tab display
│   │   ├── terminal.rs   # Terminal view
│   │   └── popup.rs      # Popup
│   └── error.rs          # Error type definitions
└── tests/                # Integration tests
```

#### 10.2.3 Error Handling

- **Internal logic**: Define custom error types with `thiserror`
- **Application layer**: Wrap errors with `anyhow`

```rust
// error.rs - Custom errors with thiserror
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("Failed to create PTY: {0}")]
    PtyCreation(#[source] std::io::Error),

    #[error("Session limit reached (max: {max})")]
    LimitReached { max: usize },

    #[error("Session not found: {id}")]
    NotFound { id: String },
}

// main.rs - Wrap with anyhow
fn main() -> anyhow::Result {
    // ...
}
```

### 10.3 Code Quality

#### 10.3.1 Formatting and Static Analysis

| Tool | Configuration | CI |
|------|---------------|-----|
| `cargo fmt` | Default | `--check` required |
| `cargo clippy` | See below | `-D warnings` required |

**clippy configuration (Cargo.toml):**

```toml
[lints.clippy]
# Basic
all = "warn"
pedantic = "warn"

# Quality maintenance
unwrap_used = "warn"
expect_used = "warn"
todo = "warn"
dbg_macro = "warn"

# For async code
await_holding_lock = "deny"

# Relaxation of pedantic
missing_errors_doc = "allow"
missing_panics_doc = "allow"
module_name_repetitions = "allow"
```

#### 10.3.2 Documentation

- **In-code documentation**: rustdoc required (public functions, structs, modules)
- **External documentation**: README.md only

### 10.4 CI/CD

#### 10.4.1 GitHub Actions

**Target platforms:** Linux only (initial scope)

**Workflow:**

```yaml
# .github/workflows/ci.yml
name: CI

on:
  push:
    branches: [main]
  pull_request:
    branches: [main]

jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy

      - name: Format check
        run: cargo fmt --check

      - name: Clippy
        run: cargo clippy -- -D warnings

      - name: Test
        run: cargo test

      - name: Coverage
        run: |
          cargo install cargo-tarpaulin
          cargo tarpaulin --out xml
        # Upload coverage report, etc.
```

### 10.5 Release

#### 10.5.1 Distribution Method

- **Initial scope**: Installable via `cargo install tazuna` (published on crates.io)
- **Future consideration**: Binary distribution via GitHub Releases, Homebrew, etc.

### 10.6 License

**MIT OR Apache-2.0** (Dual license)

Following Rust ecosystem conventions, users can choose either license.
