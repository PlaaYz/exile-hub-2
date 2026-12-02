use crate::{event::LogRecord, log::LogTailer};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const DEFAULT_TICK: Duration = Duration::from_millis(250);

pub trait Module: Send {
    /// "campaign", "price_check", ...
    fn id(&self) -> &'static str;
    /// Must never block: it runs for every event.
    fn on_event(&mut self, record: &LogRecord);
}

/// Fans every record out to all subscribers. Dropped receivers are forgotten on the next publish.
#[derive(Default)]
pub struct EventBus {
    subscribers: Mutex<Vec<Sender<Arc<LogRecord>>>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> Receiver<Arc<LogRecord>> {
        let (tx, rx) = channel();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    pub fn publish(&self, record: LogRecord) {
        let record = Arc::new(record);
        self.subscribers.lock().unwrap().retain(|tx| tx.send(record.clone()).is_ok());
    }

    /// Polls the tailer every `tick` and publishes what it parsed, until `stop` is set.
    /// Run it on its own thread.
    pub fn pump(&self, mut tailer: LogTailer, tick: Duration, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            // a read error (file briefly locked, game not installed yet) is retried next tick
            if let Ok(records) = tailer.poll_records() {
                records.into_iter().for_each(|r| self.publish(r));
            }
            thread::sleep(tick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{GameEvent, LogTime};

    fn rec(name: &str) -> LogRecord {
        LogRecord {
            time: LogTime { year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0 },
            pid: 1,
            event: GameEvent::Death { character: name.into() },
        }
    }

    #[test]
    fn fans_out_and_forgets_dropped() {
        let bus = EventBus::new();
        let a = bus.subscribe();
        let b = bus.subscribe();
        bus.publish(rec("x"));
        assert_eq!(a.recv().unwrap().event, b.recv().unwrap().event);
        drop(b);
        bus.publish(rec("y"));
        assert_eq!(bus.subscribers.lock().unwrap().len(), 1);
        assert_eq!(a.recv().unwrap().event, GameEvent::Death { character: "y".into() });
    }

    #[test]
    fn pump_stops() {
        let bus = Arc::new(EventBus::new());
        let stop = Arc::new(AtomicBool::new(false));
        let (b, s) = (bus.clone(), stop.clone());
        let h = thread::spawn(move || b.pump(LogTailer::open_from_start("does-not-exist.txt"), Duration::from_millis(5), &s));
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
    }
}
