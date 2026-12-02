//! Exile Hub 2 core: the contracts every module builds on (see SPEC.md §4).
//! Reads only Client.txt, the clipboard and public APIs.

pub mod bus;
pub mod event;
pub mod item;
pub mod log;
pub mod paths;
pub mod ratelimit;

pub use bus::{EventBus, Module, DEFAULT_TICK};
pub use event::{AreaKind, GameEvent, LogRecord, LogTime, WhisperDirection};
pub use item::{parse_item_text, ItemText, Rarity};
pub use log::{parse_line, LogTailer};
pub use ratelimit::{Limit, RateGate};
