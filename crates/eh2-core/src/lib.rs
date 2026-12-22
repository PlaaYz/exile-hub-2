//! Exile Hub 2 core: the contracts every module builds on (see SPEC.md §4).
//! Reads only Client.txt, the clipboard and public APIs.

pub mod bus;
pub mod event;
pub mod item;
pub mod log;
pub mod paths;

pub use bus::{DEFAULT_TICK, EventBus, Module};
pub use event::{AreaKind, GameEvent, LogRecord, LogTime, WhisperDirection};
pub use item::{ItemText, Rarity, parse_item_text};
pub use log::{LogTailer, SESSION_MARK, parse_line, system_message};
