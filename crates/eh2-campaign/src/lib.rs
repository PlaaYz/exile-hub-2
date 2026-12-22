//! Campaign route: which zone of the acts the player is in, and what to do there (SPEC.md §7.1).
use eh2_core::{AreaKind, GameEvent, LogRecord, Module};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub game_version: String,
    pub acts: Vec<Act>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Act {
    pub act: u8,
    pub name: String,
    pub zones: Vec<Zone>,
    /// Permanent character bonuses given in this act; the player ticks them by hand.
    #[serde(default)]
    pub bonuses: Vec<Bonus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bonus {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    /// Id from `Generating level N area "..."`. Empty when no source gave it: the zone is then found by name.
    #[serde(default)]
    pub area_id: String,
    /// Name from `[SCENE] Set Source [...]`.
    pub name: String,
    pub level: u32,
    /// What to do in the zone, pt-BR. Empty when there is no source.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Seen in a real Client.txt. Missing in the JSON means not verified, so downloaded data never claims it.
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug)]
pub enum CampaignError {
    Json(serde_json::Error),
    /// Two zones share an `area_id`, so the tracker could not tell them apart.
    DuplicateAreaId(String),
}

impl fmt::Display for CampaignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "rota da campanha inválida: {e}"),
            Self::DuplicateAreaId(id) => write!(f, "rota da campanha com area_id repetido: {id}"),
        }
    }
}

impl std::error::Error for CampaignError {}

impl Route {
    pub fn from_json(text: &str) -> Result<Route, CampaignError> {
        let route: Route = serde_json::from_str(text).map_err(CampaignError::Json)?;
        let mut ids: Vec<&str> = route.zones().map(|(_, z)| z.area_id.as_str()).filter(|id| !id.is_empty()).collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(CampaignError::DuplicateAreaId(w[0].to_string()));
        }
        Ok(route)
    }

    /// Every zone in route order, with its act number.
    fn zones(&self) -> impl Iterator<Item = (u8, &Zone)> {
        self.acts.iter().flat_map(|a| a.zones.iter().map(move |z| (a.act, z)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CampaignState {
    pub act: Option<u8>,
    /// Current zone, with its steps.
    pub zone: Option<Zone>,
    pub next_zone: Option<Zone>,
    pub character_level: Option<u32>,
    pub area_level: Option<u32>,
    /// Character level minus area level.
    pub level_gap: Option<i64>,
    /// Where the player is now; `zone` stays as the last campaign zone outside of it.
    pub location: Location,
    /// Zones of the current act, in route order.
    pub act_zones: Vec<ZoneMark>,
    pub act_bonuses: Vec<Bonus>,
    pub acts: Vec<ActProgress>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Zone,
    Town,
    Hideout,
    /// Maps, league areas, or nothing seen yet.
    #[default]
    Elsewhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActProgress {
    pub act: u8,
    pub visited: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZoneMark {
    pub name: String,
    pub level: u32,
    pub current: bool,
    pub next: bool,
    /// The player has been there; the log does not prove the objectives were done.
    pub visited: bool,
}

/// Everything the tracker remembers, so it goes on where it stopped after the app is reopened.
/// Zones are kept by id (name when there is none), so new route data does not shift them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub current: Option<String>,
    pub visited: BTreeSet<String>,
    pub character_level: Option<u32>,
    pub area_level: Option<u32>,
    pub awaiting_name: bool,
    pub location: Location,
}

fn key(z: &Zone) -> &str {
    if z.area_id.is_empty() { &z.name } else { &z.area_id }
}

pub struct CampaignTracker {
    route: Route,
    /// Index into `route.zones()`.
    current: Option<usize>,
    character_level: Option<u32>,
    area_level: Option<u32>,
    /// Last generated area was not a town/hideout and its id is not in the route: resolve it by the next scene name.
    awaiting_name: bool,
    visited: BTreeSet<String>,
    location: Location,
}

impl CampaignTracker {
    pub fn new(route: Route) -> Self {
        Self {
            route,
            current: None,
            character_level: None,
            area_level: None,
            awaiting_name: false,
            visited: BTreeSet::new(),
            location: Location::Elsewhere,
        }
    }

    pub fn state(&self) -> CampaignState {
        let at = |i: usize| self.route.zones().nth(i);
        let cur = self.current.and_then(at);
        CampaignState {
            act: cur.map(|(act, _)| act),
            zone: cur.map(|(_, z)| z.clone()),
            next_zone: self.current.and_then(|i| at(i + 1)).map(|(_, z)| z.clone()),
            character_level: self.character_level,
            area_level: self.area_level,
            location: self.location,
            act_zones: self.act_zones(),
            act_bonuses: cur.and_then(|(n, _)| self.route.acts.iter().find(|a| a.act == n)).map(|a| a.bonuses.clone()).unwrap_or_default(),
            acts: self
                .route
                .acts
                .iter()
                .map(|a| ActProgress {
                    act: a.act,
                    visited: a.zones.iter().filter(|z| self.visited.contains(key(z))).count(),
                    total: a.zones.len(),
                })
                .collect(),
            level_gap: self.character_level.zip(self.area_level).map(|(c, a)| i64::from(c) - i64::from(a)),
        }
    }

    fn act_zones(&self) -> Vec<ZoneMark> {
        let Some((act, _)) = self.current.and_then(|i| self.route.zones().nth(i)) else { return Vec::new() };
        self.route
            .zones()
            .enumerate()
            .filter(|(_, (a, _))| *a == act)
            .map(|(i, (_, z))| ZoneMark {
                name: z.name.clone(),
                level: z.level,
                current: Some(i) == self.current,
                next: self.current.is_some_and(|c| c + 1 == i),
                visited: self.visited.contains(key(z)),
            })
            .collect()
    }

    pub fn save(&self) -> Saved {
        Saved {
            current: self.current.and_then(|i| self.route.zones().nth(i)).map(|(_, z)| key(z).to_owned()),
            visited: self.visited.clone(),
            character_level: self.character_level,
            area_level: self.area_level,
            awaiting_name: self.awaiting_name,
            location: self.location,
        }
    }

    pub fn restore(&mut self, s: Saved) {
        self.current = s.current.and_then(|k| self.route.zones().position(|(_, z)| key(z) == k));
        self.visited = s.visited;
        self.character_level = s.character_level;
        self.area_level = s.area_level;
        self.awaiting_name = s.awaiting_name;
        self.location = s.location;
    }

    fn enter(&mut self, i: usize) {
        self.current = Some(i);
        self.location = Location::Zone;
        if let Some((_, z)) = self.route.zones().nth(i) {
            let k = key(z).to_owned();
            self.visited.insert(k);
        }
    }

    fn find(&self, pred: impl Fn(&Zone) -> bool) -> Option<usize> {
        // Search forward from the current zone first, so a name used twice resolves to the next occurrence.
        let start = self.current.map_or(0, |i| i + 1);
        let n = self.route.zones().count();
        (0..n).map(|k| (start + k) % n).find(|&i| self.route.zones().nth(i).is_some_and(|(_, z)| pred(z)))
    }
}

impl Module for CampaignTracker {
    fn id(&self) -> &'static str {
        "campaign"
    }

    fn on_event(&mut self, record: &LogRecord) {
        match &record.event {
            GameEvent::AreaGenerated { level, area_id, area_kind, .. } => {
                if matches!(area_kind, AreaKind::Town | AreaKind::Hideout) {
                    self.awaiting_name = false;
                    self.location = if *area_kind == AreaKind::Town { Location::Town } else { Location::Hideout };
                    return;
                }
                self.location = Location::Elsewhere;
                self.area_level = Some(*level);
                match self.find(|z| z.area_id == *area_id) {
                    Some(i) => {
                        self.enter(i);
                        self.awaiting_name = false;
                    }
                    // League areas (Sanctum shows the scene "Trial of the Sekhemas") must not be matched by name.
                    None => self.awaiting_name = matches!(area_kind, AreaKind::Campaign { .. }),
                }
            }
            GameEvent::AreaEntered { name } if self.awaiting_name => {
                self.awaiting_name = false;
                if let Some(i) = self.find(|z| z.name == *name) {
                    self.enter(i);
                }
            }
            // UNVERIFIED: whether PoE 2 logs party members' level-ups. If it does, the tracker needs the player's character name.
            GameEvent::LevelUp { level, .. } => self.character_level = Some(*level),
            _ => {}
        }
    }
}
