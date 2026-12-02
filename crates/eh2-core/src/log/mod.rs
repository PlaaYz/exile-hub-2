//! Client.txt reader: `parse_line` (pure) and `LogTailer` (file IO).
mod parse;
mod tail;

pub use parse::parse_line;
pub use tail::LogTailer;
