//! Pinnacle boss sessions: arena entries, attempts, deaths and time (SPEC.md §8.3).
use eh2_core::{AreaKind, GameEvent, LogRecord, LogTime, Module};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bosses {
    pub game_version: String,
    pub pinnacles: Vec<Pinnacle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinnacle {
    pub name: String,
    /// Arena id from `Generating level N area "..."`. Empty when no source gave it: the arena is never matched.
    #[serde(default)]
    pub area_id: String,
    /// Arena name as the game shows it.
    #[serde(default)]
    pub area_name: String,
    /// Area level; `None` when no source gave it.
    #[serde(default)]
    pub level: Option<u32>,
    /// What it takes to enter, pt-BR.
    pub entry: String,
    /// The `area_id` was seen in a real Client.txt.
    #[serde(default)]
    pub verified: bool,
    /// URLs the facts came from.
    #[serde(default)]
    pub sources: Vec<String>,
}


#[derive(Debug)]
pub enum BossError {
    Json(serde_json::Error),
    /// Two pinnacles share an `area_id`, so the tracker could not tell them apart.
    DuplicateAreaId(String),
}

impl fmt::Display for BossError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "dados dos chefes inválidos: {e}"),
            Self::DuplicateAreaId(id) => write!(f, "dados dos chefes com area_id repetido: {id}"),
        }
    }
}

impl std::error::Error for BossError {}

impl Bosses {
    pub fn from_json(text: &str) -> Result<Bosses, BossError> {
        let bosses: Bosses = serde_json::from_str(text).map_err(BossError::Json)?;
        let mut ids: Vec<&str> = bosses
            .pinnacles
            .iter()
            .map(|p| p.area_id.as_str())
            .filter(|id| !id.is_empty())
            .collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(BossError::DuplicateAreaId(w[0].to_string()));
        }
        Ok(bosses)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// No log line proves the kill. Always the case today: the core emits no event for boss dialogue.
    Unknown,
    Killed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BossSession {
    pub boss: String,
    pub area_id: String,
    pub area_level: u32,
    pub started_at: LogTime,
    /// Times the arena was generated with the same seed during the session (1 = first entry).
    pub attempts: u32,
    /// Deaths in the arena (any character there, as `GameEvent::Death`).
    pub deaths: u32,
    /// From the first entry to the last time the player was seen in the arena.
    pub duration_secs: i64,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BossState {
    /// Open session: in the arena, or in town/hideout between attempts.
    pub current: Option<BossSession>,
    /// Closed sessions, oldest first.
    pub history: Vec<BossSession>,
}

pub struct BossTracker {
    bosses: Bosses,
    current: Option<BossSession>,
    history: Vec<BossSession>,
    in_arena: bool,
    /// Seed of the open session's arena: a new seed is a new fight (new fragments), not a retry.
    seed: u64,
    /// Game process of the last record: a new one means the game was restarted.
    pid: u32,
    last_seen: i64,
    /// Seconds of the open session during which the game was closed.
    offline: i64,
    /// The game was closed inside the arena: going back in is the same attempt.
    resume: bool,
}

const HISTORY_MAX: usize = 100;

impl BossTracker {
    pub fn new(bosses: Bosses) -> Self {
        Self {
            bosses,
            current: None,
            history: Vec::new(),
            in_arena: false,
            seed: 0,
            pid: 0,
            last_seen: 0,
            offline: 0,
            resume: false,
        }
    }

    pub fn state(&self) -> BossState {
        BossState {
            current: self.current.clone(),
            history: self.history.clone(),
        }
    }

    /// Extends the open session up to `now` while the player is in the arena.
    fn touch(&mut self, now: &LogTime) {
        if let Some(s) = self.current.as_mut().filter(|_| self.in_arena) {
            // The PC clock can go back.
            s.duration_secs = (now.seconds() - s.started_at.seconds() - self.offline).max(0);
        }
    }

    fn close(&mut self) {
        self.history.extend(self.current.take());
        if self.history.len() > HISTORY_MAX {
            self.history.remove(0);
        }
    }
}

impl Module for BossTracker {
    fn id(&self) -> &'static str {
        "bosses"
    }

    fn on_event(&mut self, record: &LogRecord) {
        let now = &record.time;
        if record.pid != self.pid {
            // the time the game was closed is not fight time
            self.pid = record.pid;
            if self.current.is_some() {
                self.offline += (now.seconds() - self.last_seen).max(0);
                self.resume = self.in_arena;
            }
            self.in_arena = false;
        }
        self.last_seen = now.seconds();
        self.touch(now);
        match &record.event {
            GameEvent::AreaGenerated {
                level,
                area_id,
                area_kind,
                seed,
            } => {
                // `_Quest` arenas (campaign version) are the same fight.
                let area_id = area_id.strip_suffix("_Quest").unwrap_or(area_id);
                let boss = self
                    .bosses
                    .pinnacles
                    .iter()
                    .find(|p| !p.area_id.is_empty() && p.area_id == area_id)
                    .map(|p| p.name.clone());
                self.in_arena = boss.is_some();
                let same = self.seed == *seed && self.current.as_ref().is_some_and(|s| s.area_id == area_id);
                match boss {
                    Some(_) if same => {
                        if let Some(s) = self.current.as_mut()
                            && !std::mem::take(&mut self.resume)
                        {
                            s.attempts += 1;
                        }
                    }
                    Some(boss) => {
                        let session = BossSession {
                            boss,
                            area_id: area_id.to_string(),
                            area_level: *level,
                            started_at: now.clone(),
                            attempts: 1,
                            deaths: 0,
                            duration_secs: 0,
                            outcome: Outcome::Unknown,
                        };
                        self.close();
                        self.offline = 0;
                        self.resume = false;
                        self.current = Some(session);
                        self.seed = *seed;
                    }
                    // Between attempts: the session stays open until another area is generated.
                    None if matches!(area_kind, AreaKind::Town | AreaKind::Hideout) => {}
                    None => self.close(),
                }
            }
            GameEvent::Death { .. } if self.in_arena => {
                if let Some(s) = self.current.as_mut() {
                    s.deaths += 1;
                }
            }
            _ => {}
        }
    }
}
