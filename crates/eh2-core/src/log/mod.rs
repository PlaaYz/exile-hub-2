//! Client.txt reader: `parse_line, system_message` (pure) and `LogTailer` (file IO).
mod parse;
mod tail;

pub use parse::{parse_line, system_message};
pub use tail::{LogTailer, SESSION_MARK};
