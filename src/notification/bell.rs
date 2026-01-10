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

    /// Ring with custom writer (for testing)
    #[cfg(test)]
    pub(crate) fn ring_to<W: Write>(writer: &mut W) -> io::Result<()> {
        writer.write_all(b"\x07")?;
        writer.flush()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn ring_to_writes_bel() {
        let mut buffer = Vec::new();
        TerminalBell::ring_to(&mut buffer).expect("ring bell");
        assert_eq!(buffer, b"\x07");
    }

    #[test]
    fn ring_to_flushes() {
        use std::io::Cursor;
        let mut cursor = Cursor::new(Vec::new());
        TerminalBell::ring_to(&mut cursor).expect("ring bell");
        assert_eq!(cursor.into_inner(), b"\x07");
    }

    #[test]
    fn ring_to_write_error() {
        struct FailingWriter;
        impl io::Write for FailingWriter {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("test error"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut writer = FailingWriter;
        let result = TerminalBell::ring_to(&mut writer);
        assert!(result.is_err());
    }
}
