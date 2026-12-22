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
        let mut ids: Vec<&str> = bosses.pinnacles.iter().map(|p| p.area_id.as_str()).filter(|id| !id.is_empty()).collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(BossError::DuplicateAreaId(w[0].to_string()));
        }
        Ok(bosses)
    }
}

/// The log has no line that proves a kill, so a session never claims one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BossState {
    /// Open session: in the arena, or in town/hideout between attempts.
    pub current: Option<BossSession>,
    /// Closed sessions, oldest first.
    pub history: Vec<BossSession>,
    /// The player is inside the arena of `current` (false: left it, may still go back).
    pub in_arena: bool,
    /// Totals over `history`.
    pub summary: Option<Summary>,
    /// `history` grouped by boss.
    pub per_boss: Vec<BossRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BossRow {
    pub boss: String,
    pub fights: usize,
    pub attempts: u32,
    pub deaths: u32,
    pub avg_secs: i64,
    /// Entries per day (`2026-05-19`), so the window can pick today.
    pub attempts_by_day: std::collections::BTreeMap<String, u32>,
}

fn per_boss(history: &[BossSession], current: Option<&BossSession>) -> Vec<BossRow> {
    let mut groups: std::collections::BTreeMap<&str, Vec<&BossSession>> = Default::default();
    history.iter().chain(current).for_each(|b| groups.entry(&b.boss).or_default().push(b));
    groups
        .into_iter()
        .map(|(boss, g)| {
            let mut attempts_by_day: std::collections::BTreeMap<String, u32> = Default::default();
            for b in &g {
                let t = &b.started_at;
                *attempts_by_day.entry(format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)).or_default() += b.attempts;
            }
            BossRow {
                boss: boss.to_owned(),
                fights: g.len(),
                attempts: g.iter().map(|b| b.attempts).sum(),
                deaths: g.iter().map(|b| b.deaths).sum(),
                avg_secs: g.iter().map(|b| b.duration_secs).sum::<i64>() / g.len() as i64,
                attempts_by_day,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub fights: usize,
    pub attempts: u32,
    pub deaths: u32,
    pub total_secs: i64,
    pub avg_secs: i64,
}

fn summarize(history: &[BossSession]) -> Option<Summary> {
    let total_secs: i64 = history.iter().map(|b| b.duration_secs).sum();
    Some(Summary {
        fights: history.len(),
        attempts: history.iter().map(|b| b.attempts).sum(),
        deaths: history.iter().map(|b| b.deaths).sum(),
        total_secs,
        avg_secs: total_secs.checked_div(history.len() as i64)?,
    })
}

/// Everything the tracker remembers, so it goes on where it stopped after the app is reopened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub current: Option<BossSession>,
    pub history: Vec<BossSession>,
    pub in_arena: bool,
    pub seed: u64,
    pub pid: u32,
    pub last_seen: i64,
    pub offline: i64,
    pub resume: bool,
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
        Self { bosses, current: None, history: Vec::new(), in_arena: false, seed: 0, pid: 0, last_seen: 0, offline: 0, resume: false }
    }

    pub fn state(&self) -> BossState {
        BossState {
            current: self.current.clone(),
            history: self.history.clone(),
            in_arena: self.in_arena,
            summary: summarize(&self.history),
            per_boss: per_boss(&self.history, self.current.as_ref()),
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            current: self.current.clone(),
            history: self.history.clone(),
            in_arena: self.in_arena,
            seed: self.seed,
            pid: self.pid,
            last_seen: self.last_seen,
            offline: self.offline,
            resume: self.resume,
        }
    }

    pub fn restore(&mut self, s: Saved) {
        self.current = s.current;
        self.history = s.history;
        self.in_arena = s.in_arena;
        self.seed = s.seed;
        self.pid = s.pid;
        self.last_seen = s.last_seen;
        self.offline = s.offline;
        self.resume = s.resume;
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
            GameEvent::AreaGenerated { level, area_id, area_kind, seed } => {
                // `_Quest` arenas (campaign version) are the same fight.
                let area_id = area_id.strip_suffix("_Quest").unwrap_or(area_id);
                let boss = self.bosses.pinnacles.iter().find(|p| !p.area_id.is_empty() && p.area_id == area_id).map(|p| p.name.clone());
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
