//! What happened in the game. The only source of truth; modules never read Client.txt.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LogTime {
    /// Seconds since 1970-01-01 in the log's own clock (local time, no zone): only for differences.
    pub fn seconds(&self) -> i64 {
        // days from civil date (Howard Hinnant's algorithm)
        let (m, d) = (i64::from(self.month), i64::from(self.day));
        let y = i64::from(self.year) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
        days * 86_400 + i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 + i64::from(self.second)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogRecord {
    pub time: LogTime,
    pub pid: u32,
    pub event: GameEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WhisperDirection {
    From,
    To,
}

/// Serialized as `{"kind":"area_generated",...}`: the format the UI gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GameEvent {
    AreaGenerated {
        level: u32,
        area_id: String,
        seed: u64,
        area_kind: AreaKind,
    },
    /// Display name of the area, from `[SCENE] Set Source [...]` (PoE 2 has no "You have entered").
    AreaEntered {
        name: String,
    },
    InstanceConnecting {
        address: String,
    },
    /// `class` is the ascendancy once the character has one ("Stormweaver").
    LevelUp {
        character: String,
        class: String,
        level: u32,
    },
    /// Any character in the area, not only the player's.
    Death {
        character: String,
    },
    /// `from` is the other player: the sender for `From`, the recipient for `To`.
    Whisper {
        direction: WhisperDirection,
        from: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AreaKind {
    Town,
    Hideout,
    Campaign { act: u8 },
    Map,
    Unknown,
}

impl AreaKind {
    pub fn classify(area_id: &str) -> Self {
        if area_id.contains("Hideout") {
            return Self::Hideout;
        }
        // acts write "_town"; the endgame hub is "G_Endgame_Town" (real 1.0.0c log)
        if area_id.to_ascii_lowercase().ends_with("_town") {
            return Self::Town;
        }
        if let Some(rest) = area_id.strip_prefix('G')
            && let Some((act, _)) = rest.split_once('_')
            && let Ok(act) = act.parse()
        {
            return Self::Campaign { act };
        }
        // Source: 155 `Map*` ids in repoe-fork poe2 world_areas.json (0.5.5.10), incl. towers, uniques and
        // `MapUberBoss_*` pinnacle arenas. UNVERIFIED in a real log: confirm with an endgame Client.txt.
        if area_id.starts_with("Map") {
            return Self::Map;
        }
        // League areas (Abyss_Hub, Conquerors_*, Sanctum_1_Foyer_1) stay Unknown.
        Self::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_ids_seen_in_real_poe2_log() {
        assert_eq!(AreaKind::classify("G1_town"), AreaKind::Town);
        assert_eq!(AreaKind::classify("G2_town"), AreaKind::Town);
        assert_eq!(AreaKind::classify("G_Endgame_Town"), AreaKind::Town);
        assert_eq!(AreaKind::classify("MapSpring_"), AreaKind::Map);
        assert_eq!(AreaKind::classify("G1_1"), AreaKind::Campaign { act: 1 });
        assert_eq!(AreaKind::classify("G2_3a"), AreaKind::Campaign { act: 2 });
        assert_eq!(AreaKind::classify("G2_10_2"), AreaKind::Campaign { act: 2 });
        assert_eq!(AreaKind::classify("HideoutShoreline"), AreaKind::Hideout);
        assert_eq!(AreaKind::classify("HideoutVampireManor"), AreaKind::Hideout);
        assert_eq!(AreaKind::classify("Abyss_Hub"), AreaKind::Unknown);
        assert_eq!(AreaKind::classify("IncursionHub"), AreaKind::Unknown);
    }

    #[test]
    fn seconds_across_midnight_month_and_leap_day() {
        let t = |year, month, day, hour, minute, second| LogTime { year, month, day, hour, minute, second };
        assert_eq!(t(1970, 1, 1, 0, 0, 0).seconds(), 0);
        assert_eq!(t(2026, 5, 16, 17, 31, 45).seconds(), 1_778_952_705);
        assert_eq!(t(2026, 6, 1, 0, 0, 5).seconds() - t(2026, 5, 31, 23, 59, 55).seconds(), 10);
        assert_eq!(t(2028, 3, 1, 0, 0, 0).seconds() - t(2028, 2, 28, 0, 0, 0).seconds(), 2 * 86_400);
    }

    #[test]
    fn json_uses_kind_tag() {
        let e = GameEvent::AreaGenerated { level: 1, area_id: "G1_1".into(), seed: 7, area_kind: AreaKind::Campaign { act: 1 } };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"kind":"area_generated","level":1,"area_id":"G1_1","seed":7,"area_kind":{"kind":"campaign","act":1}}"#
        );
    }
}
