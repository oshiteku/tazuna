//! Terminal bell notification.
//!
//! Simple BEL character output for audio notification.

use std::io::{self, Write};

/// Terminal bell notification
pub struct TerminalBell;

impl TerminalBell {
    /// Ring the terminal bell (BEL character \x07)
    pub fn ring() -> io::Result<()> {
        io::stdout().write_all(b"\x07")?;
        io::stdout().flush()
    }
}
