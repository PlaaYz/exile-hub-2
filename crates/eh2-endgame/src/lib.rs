//! Endgame: waystone tiers, map sessions and waystone clipboard text (SPEC.md §8.2).
use eh2_core::{AreaKind, GameEvent, ItemText, LogRecord, LogTime, Module, Rarity};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndgameData {
    pub game_version: String,
    pub tiers: Vec<TierLevel>,
    pub maps: Vec<MapInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierLevel {
    pub tier: u8,
    pub area_level: u32,
    #[serde(default)] // missing = not seen in a real log
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapInfo {
    /// Id from `Generating level N area "..."`.
    pub id: String,
    pub name: String,
    #[serde(default)] // missing = not seen in a real log
    pub verified: bool,
}

#[derive(Debug)]
pub enum EndgameError {
    Json(serde_json::Error),
    DuplicateMapId(String),
}

impl fmt::Display for EndgameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "dados do endgame inválidos: {e}"),
            Self::DuplicateMapId(id) => write!(f, "dados do endgame com id de mapa repetido: {id}"),
        }
    }
}

impl std::error::Error for EndgameError {}

impl EndgameData {
    pub fn from_json(text: &str) -> Result<Self, EndgameError> {
        let data: Self = serde_json::from_str(text).map_err(EndgameError::Json)?;
        let mut ids: Vec<&str> = data.maps.iter().map(|m| m.id.as_str()).collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(EndgameError::DuplicateMapId(w[0].to_string()));
        }
        Ok(data)
    }

    pub fn area_level(&self, tier: u8) -> Option<u32> {
        self.tiers.iter().find(|t| t.tier == tier).map(|t| t.area_level)
    }

    pub fn tier_for_level(&self, area_level: u32) -> Option<u8> {
        self.tiers.iter().find(|t| t.area_level == area_level).map(|t| t.tier)
    }

    pub fn map(&self, id: &str) -> Option<&MapInfo> {
        self.maps.iter().find(|m| m.id == id)
    }
}

// ---------- waystone ----------

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct WaystoneStats {
    pub revives_available: Option<i32>,
    pub pack_size: Option<i32>,
    pub magic_monsters: Option<i32>,
    pub rare_monsters: Option<i32>,
    pub waystone_drop_chance: Option<i32>,
    pub item_rarity: Option<i32>,
    pub monster_rarity: Option<i32>,
    pub monster_effectiveness: Option<i32>,
    /// UNVERIFIED: not among Exiled-Exchange-2's waystone labels (0.5); kept because older waystones had it.
    pub item_quantity: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waystone {
    pub tier: u8,
    pub rarity: Rarity,
    pub name: Option<String>,
    pub item_level: Option<u32>,
    pub stats: WaystoneStats,
    /// Mod lines as copied; advanced-copy `{ ... }` header lines are dropped.
    pub mods: Vec<String>,
    /// Only the advanced copy (Ctrl+Alt+C) says which mod is which.
    pub prefixes: Vec<String>,
    pub suffixes: Vec<String>,
    pub corrupted: bool,
}

/// None when the item is not a waystone or has no tier.
pub fn parse_waystone(item: &ItemText) -> Option<Waystone> {
    let mut tier = tier_from_base(&item.base);
    if tier.is_none()
        && item.item_class.as_deref() != Some("Waystones")
        && !item.sections.iter().flatten().any(|l| l.starts_with("Nível da Pedra-guia: "))
    {
        return None;
    }
    let mut w = Waystone {
        tier: 0,
        rarity: item.rarity.clone(),
        name: item.name.clone(),
        item_level: None,
        stats: WaystoneStats::default(),
        mods: Vec::new(),
        prefixes: Vec::new(),
        suffixes: Vec::new(),
        corrupted: false,
    };
    for section in &item.sections {
        let mut is_mods = true;
        for line in section {
            let s = &mut w.stats;
            let slot = match line.split_once(": ").map(|(k, _)| k) {
                Some("Revives Available" | "Renascimentos Disponíveis") => Some(&mut s.revives_available),
                Some("Pack Size" | "Monster Pack Size" | "Tamanho de Grupos de Monstros") => Some(&mut s.pack_size),
                Some("Magic Monsters" | "Monstros Mágicos") => Some(&mut s.magic_monsters),
                Some("Rare Monsters" | "Monstros Raros") => Some(&mut s.rare_monsters),
                Some("Waystone Drop Chance" | "Chance de obtenção de Pedra-guia") => Some(&mut s.waystone_drop_chance),
                Some("Item Rarity" | "Raridade de Itens") => Some(&mut s.item_rarity),
                Some("Monster Rarity" | "Raridade de Monstros") => Some(&mut s.monster_rarity),
                Some("Monster Effectiveness" | "Efetividade dos Monstros") => Some(&mut s.monster_effectiveness),
                Some("Item Quantity") => Some(&mut s.item_quantity),
                _ => None,
            };
            if let Some(slot) = slot {
                *slot = number(line);
                is_mods = false;
            } else if let Some(v) = line.strip_prefix("Waystone Tier: ").or_else(|| line.strip_prefix("Nível da Pedra-guia: ")) {
                tier = tier.or_else(|| v.trim().parse().ok());
                is_mods = false;
            } else if let Some(v) = line.strip_prefix("Item Level: ").or_else(|| line.strip_prefix("Nível do Item: ")) {
                w.item_level = v.trim().parse().ok();
                is_mods = false;
            } else if line == "Corrupted" || line == "Corrompido" {
                w.corrupted = true;
                is_mods = false;
            } else if line.starts_with("Can be used in a Map Device") || line.starts_with("Nível dos Monstros: ") {
                is_mods = false;
            }
        }
        if is_mods {
            let mut kind = None;
            for line in section {
                if let Some(header) = line.strip_prefix('{') {
                    let header = header.trim_start();
                    kind = if header.starts_with("Prefix") || header.starts_with("Modificador de Prefixo") {
                        Some(true)
                    } else if header.starts_with("Suffix") || header.starts_with("Modificador de Sufixo") {
                        Some(false)
                    } else {
                        None
                    };
                    continue;
                }
                match kind {
                    Some(true) => w.prefixes.push(line.clone()),
                    Some(false) => w.suffixes.push(line.clone()),
                    None => {}
                }
                w.mods.push(line.clone());
            }
        }
    }
    w.tier = tier?;
    Some(w)
}

/// `Waystone (Tier 14)` / `Pedra-guia (Nível 14)`, also inside a magic name.
/// Portuguese labels as Exiled-Exchange-2 reads them from the client; not yet seen on a copied item here.
fn tier_from_base(base: &str) -> Option<u8> {
    ["Waystone (Tier ", "Pedra-guia (Nível "].iter().find_map(|p| base[base.find(p)? + p.len()..].split_once(')')?.0.parse().ok())
}

/// `Pack Size: +34% (augmented)` → 34; `Revives Available: 2 (augmented)` → 2.
fn number(line: &str) -> Option<i32> {
    let v = line.split_once(": ")?.1.split_whitespace().next()?;
    v.trim_start_matches('+').trim_end_matches('%').parse().ok()
}

// ---------- map sessions ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapSession {
    pub area_id: String,
    /// From the data file, or the `[SCENE] Set Source` name seen inside the map.
    pub name: Option<String>,
    pub area_level: u32,
    pub tier: Option<u8>,
    pub seed: u64,
    pub started: LogTime,
    /// From the map's generation to the last time the player left it (or the last event, while open).
    pub duration_secs: i64,
    pub deaths: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndgameState {
    pub current: Option<MapSession>,
    /// Finished sessions, oldest first.
    pub history: Vec<MapSession>,
    /// Totals over `history`.
    pub summary: Option<Summary>,
    /// The player is inside `current` right now (not in town between portals).
    pub in_map: bool,
    /// `history` grouped by map, most played first.
    pub by_map: Vec<MapRow>,
    /// `history` grouped by the day each map started, newest first.
    pub days: Vec<DayRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MapRow {
    pub name: String,
    pub tier: Option<u8>,
    pub runs: usize,
    pub avg_secs: i64,
    pub deaths: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayRow {
    /// `2026-05-19`, in the log's own clock.
    pub date: String,
    pub maps: usize,
    pub deaths: u32,
    pub total_secs: i64,
}

fn by_map(history: &[MapSession]) -> Vec<MapRow> {
    let mut groups: std::collections::BTreeMap<&str, Vec<&MapSession>> = Default::default();
    history.iter().for_each(|m| groups.entry(&m.area_id).or_default().push(m));
    let mut rows: Vec<MapRow> = groups
        .into_values()
        .map(|g| MapRow {
            name: g.iter().rev().find_map(|m| m.name.clone()).unwrap_or_else(|| g[0].area_id.clone()),
            tier: g.iter().rev().find_map(|m| m.tier),
            runs: g.len(),
            avg_secs: g.iter().map(|m| m.duration_secs).sum::<i64>() / g.len() as i64,
            deaths: g.iter().map(|m| m.deaths).sum(),
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.runs));
    rows
}

fn days(history: &[MapSession]) -> Vec<DayRow> {
    let mut days: std::collections::BTreeMap<String, DayRow> = Default::default();
    for m in history {
        let t = &m.started;
        let date = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
        let d = days.entry(date.clone()).or_insert(DayRow { date, maps: 0, deaths: 0, total_secs: 0 });
        d.maps += 1;
        d.deaths += m.deaths;
        d.total_secs += m.duration_secs;
    }
    days.into_values().rev().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub maps: usize,
    pub total_secs: i64,
    pub avg_secs: i64,
    pub deaths: u32,
    pub fastest: MapSession,
    pub slowest: MapSession,
}

fn summarize(history: &[MapSession]) -> Option<Summary> {
    let total_secs: i64 = history.iter().map(|m| m.duration_secs).sum();
    Some(Summary {
        maps: history.len(),
        total_secs,
        avg_secs: total_secs.checked_div(history.len() as i64)?,
        deaths: history.iter().map(|m| m.deaths).sum(),
        fastest: history.iter().min_by_key(|m| m.duration_secs)?.clone(),
        slowest: history.iter().max_by_key(|m| m.duration_secs)?.clone(),
    })
}

/// Everything the tracker remembers, so it goes on where it stopped after the app is reopened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub current: Option<MapSession>,
    pub history: Vec<MapSession>,
    pub left_map: bool,
    pub awaiting_name: bool,
    pub pid: u32,
    pub last_seen: i64,
    pub offline: i64,
}

const HISTORY_MAX: usize = 100;

pub struct MapTracker {
    data: EndgameData,
    current: Option<MapSession>,
    history: Vec<MapSession>,
    /// The player is in town/hideout; the next map-related area decides whether the session goes on.
    left_map: bool,
    awaiting_name: bool,
    /// Game process of the last record: a new one means the game was restarted.
    pid: u32,
    last_seen: i64,
    /// Seconds of the open session during which the game was closed.
    offline: i64,
}

impl MapTracker {
    pub fn new(data: EndgameData) -> Self {
        Self { data, current: None, history: Vec::new(), left_map: false, awaiting_name: false, pid: 0, last_seen: 0, offline: 0 }
    }

    pub fn state(&self) -> EndgameState {
        EndgameState {
            current: self.current.clone(),
            history: self.history.clone(),
            summary: summarize(&self.history),
            in_map: self.current.is_some() && !self.left_map,
            by_map: by_map(&self.history),
            days: days(&self.history),
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            current: self.current.clone(),
            history: self.history.clone(),
            left_map: self.left_map,
            awaiting_name: self.awaiting_name,
            pid: self.pid,
            last_seen: self.last_seen,
            offline: self.offline,
        }
    }

    pub fn restore(&mut self, s: Saved) {
        self.current = s.current;
        self.history = s.history;
        self.left_map = s.left_map;
        self.awaiting_name = s.awaiting_name;
        self.pid = s.pid;
        self.last_seen = s.last_seen;
        self.offline = s.offline;
    }

    fn close(&mut self) {
        self.history.extend(self.current.take());
        if self.history.len() > HISTORY_MAX {
            self.history.remove(0);
        }
        self.left_map = false;
        self.awaiting_name = false;
    }

    fn is_map(&self, area_id: &str, kind: &AreaKind) -> bool {
        // AreaKind::Map covers `Map*` ids; the data file is a fallback while classify is unconfirmed.
        // Citadels are Atlas maps; the other `MapUberBoss_*` are pinnacle arenas of eh2-bosses.
        (!area_id.starts_with("MapUberBoss_") || area_id.contains("Citadel"))
            && (*kind == AreaKind::Map || self.data.map(area_id).is_some())
    }
}

impl Module for MapTracker {
    fn id(&self) -> &'static str {
        "endgame"
    }

    fn on_event(&mut self, record: &LogRecord) {
        let now = record.time.seconds();
        if record.pid != self.pid {
            // the time the game was closed is not map time; the session stays open (crash, same seed)
            if self.current.is_some() {
                self.offline += (now - self.last_seen).max(0);
            }
            self.pid = record.pid;
            self.left_map = self.current.is_some();
            self.awaiting_name = false;
        }
        self.last_seen = now;
        match &record.event {
            GameEvent::AreaGenerated { level, area_id, seed, area_kind } => {
                if matches!(area_kind, AreaKind::Town | AreaKind::Hideout) {
                    self.awaiting_name = false;
                    if let Some(s) = &mut self.current
                        && !self.left_map
                    {
                        s.duration_secs = (now - s.started.seconds() - self.offline).max(0); // PC clock may go back
                        self.left_map = true;
                    }
                    return;
                }
                if !self.is_map(area_id, area_kind) {
                    // Sub-areas reached from inside a map keep the session; anything else after leaving ends it.
                    if self.left_map {
                        self.close();
                    }
                    return;
                }
                if let Some(s) = &self.current
                    && s.area_id == *area_id
                    && s.seed == *seed
                {
                    self.left_map = false; // back through the portal
                    return;
                }
                self.close();
                self.offline = 0;
                self.current = Some(MapSession {
                    area_id: area_id.clone(),
                    name: self.data.map(area_id).map(|m| m.name.clone()),
                    area_level: *level,
                    tier: self.data.tier_for_level(*level),
                    seed: *seed,
                    started: record.time.clone(),
                    duration_secs: 0,
                    deaths: 0,
                });
                self.awaiting_name = true;
            }
            GameEvent::AreaEntered { name } if self.awaiting_name => {
                self.awaiting_name = false;
                if let Some(s) = &mut self.current {
                    s.name.get_or_insert_with(|| name.clone());
                }
            }
            GameEvent::Death { .. } if !self.left_map => {
                // UNVERIFIED: Death fires for any character in the area (party members too).
                if let Some(s) = &mut self.current {
                    s.deaths += 1;
                }
            }
            _ => {}
        }
        if let Some(s) = &mut self.current
            && !self.left_map
        {
            s.duration_secs = (now - s.started.seconds() - self.offline).max(0); // PC clock may go back
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tier_and_numbers() {
        assert_eq!(super::tier_from_base("Waystone (Tier 14)"), Some(14));
        assert_eq!(super::tier_from_base("Shocking Waystone (Tier 3) of Splitting"), Some(3));
        assert_eq!(super::tier_from_base("Ruby Ring"), None);
        assert_eq!(super::number("Pack Size: +34% (augmented)"), Some(34));
        assert_eq!(super::number("Revives Available: 2 (augmented)"), Some(2));
        assert_eq!(super::number("Monster Effectiveness: -10%"), Some(-10));
    }
}
