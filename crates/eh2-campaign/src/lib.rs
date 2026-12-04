//! Campaign route: which zone of the acts and interludes the player is in, and what to do there (SPEC.md §7.1).
use eh2_core::{AreaKind, GameEvent, LogRecord, Module};
use serde::{Deserialize, Serialize};
use std::fmt;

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
        let mut ids: Vec<&str> = route
            .zones()
            .map(|(_, z)| z.area_id.as_str())
            .filter(|id| !id.is_empty())
            .collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(CampaignError::DuplicateAreaId(w[0].to_string()));
        }
        Ok(route)
    }

    /// Every zone in route order, with its act number.
    fn zones(&self) -> impl Iterator<Item = (u8, &Zone)> {
        self.acts
            .iter()
            .flat_map(|a| a.zones.iter().map(move |z| (a.act, z)))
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
}

pub struct CampaignTracker {
    route: Route,
    /// Index into `route.zones()`.
    current: Option<usize>,
    character_level: Option<u32>,
    area_level: Option<u32>,
    /// Last generated area was not a town/hideout and its id is not in the route: resolve it by the next scene name.
    awaiting_name: bool,
}

impl CampaignTracker {
    pub fn new(route: Route) -> Self {
        Self {
            route,
            current: None,
            character_level: None,
            area_level: None,
            awaiting_name: false,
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
            level_gap: self
                .character_level
                .zip(self.area_level)
                .map(|(c, a)| i64::from(c) - i64::from(a)),
        }
    }

    fn find(&self, pred: impl Fn(&Zone) -> bool) -> Option<usize> {
        // Search forward from the current zone first, so a name used twice resolves to the next occurrence.
        let start = self.current.map_or(0, |i| i + 1);
        let n = self.route.zones().count();
        (0..n)
            .map(|k| (start + k) % n)
            .find(|&i| self.route.zones().nth(i).is_some_and(|(_, z)| pred(z)))
    }
}

impl Module for CampaignTracker {
    fn id(&self) -> &'static str {
        "campaign"
    }

    fn on_event(&mut self, record: &LogRecord) {
        match &record.event {
            GameEvent::AreaGenerated {
                level,
                area_id,
                area_kind,
                ..
            } => {
                if matches!(area_kind, AreaKind::Town | AreaKind::Hideout) {
                    self.awaiting_name = false;
                    return;
                }
                self.area_level = Some(*level);
                match self.find(|z| z.area_id == *area_id) {
                    Some(i) => {
                        self.current = Some(i);
                        self.awaiting_name = false;
                    }
                    // League areas (Sanctum shows the scene "Trial of the Sekhemas") must not be matched by name.
                    None => {
                        self.awaiting_name =
                            matches!(area_kind, AreaKind::Campaign { .. }) || is_interlude(area_id)
                    }
                }
            }
            GameEvent::AreaEntered { name } if self.awaiting_name => {
                self.awaiting_name = false;
                if let Some(i) = self.find(|z| z.name == *name) {
                    self.current = Some(i);
                }
            }
            // UNVERIFIED: whether PoE 2 logs party members' level-ups. If it does, the tracker needs the player's character name.
            GameEvent::LevelUp { level, .. } => self.character_level = Some(*level),
            _ => {}
        }
    }
}

/// Interlude ids look like `P1_6` (poe2db); `AreaKind` classifies them as `Unknown`.
fn is_interlude(area_id: &str) -> bool {
    area_id
        .strip_prefix('P')
        .and_then(|r| r.split_once('_'))
        .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn interlude_ids() {
        // UNVERIFIED: P<n>_<m> ids come from poe2db (P1_6, P2_7, P3_7); confirm with a Client.txt that reaches the interludes.
        assert!(super::is_interlude("P1_6"));
        assert!(!super::is_interlude("Sanctum_1_Foyer_1"));
        assert!(!super::is_interlude("P_1"));
    }
}
