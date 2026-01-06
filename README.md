# jinba

TUI tool for managing multiple Claude Code sessions in parallel.

## Features

- Multiple PTY-based Claude Code sessions
- git worktree integration
- Claude Code hooks-based notifications
- Tab/popup UI with ratatui

## Usage

### Key Bindings

| Key | Action |
|-----|--------|
| `Ctrl+t` | Create new session |
| `Ctrl+w` | Terminate current session |
| `Ctrl+n` / `Ctrl+p` | Switch to next/previous session |
| `Ctrl+s` | Display session list popup |
| `Ctrl+q` | Exit jinba |

### Text Selection

Mouse events are captured by jinba for tab switching and scrolling.
To select and copy text, use **Shift+drag** (standard terminal emulator behavior).

## Documentation

See [requirements.md](./requirements.md) for detailed specifications.

## License

MIT OR Apache-2.0
