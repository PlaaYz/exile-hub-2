//! What happened in the game. The only source of truth; modules never read Client.txt.
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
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
    AreaGenerated { level: u32, area_id: String, seed: u64, area_kind: AreaKind },
    /// Display name of the area, from `[SCENE] Set Source [...]` (PoE 2 has no "You have entered").
    AreaEntered { name: String },
    InstanceConnecting { address: String },
    /// `class` is the ascendancy once the character has one ("Stormweaver").
    LevelUp { character: String, class: String, level: u32 },
    /// Any character in the area, not only the player's.
    Death { character: String },
    /// `from` is the other player: the sender for `From`, the recipient for `To`.
    Whisper { direction: WhisperDirection, from: String, message: String },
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
        if area_id.ends_with("_town") {
            return Self::Town;
        }
        if let Some(rest) = area_id.strip_prefix('G')
            && let Some((act, _)) = rest.split_once('_')
            && let Ok(act) = act.parse()
        {
            return Self::Campaign { act };
        }
        // UNVERIFIED: map ids in PoE 2. Confirm with a Client.txt from an endgame session.
        if area_id.starts_with("Map") {
            return Self::Map;
        }
        // UNVERIFIED: interlude ids. League areas seen (Abyss_Hub, Sanctum_1_Foyer_1, IncursionHub) stay Unknown.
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
        assert_eq!(AreaKind::classify("G1_1"), AreaKind::Campaign { act: 1 });
        assert_eq!(AreaKind::classify("G2_3a"), AreaKind::Campaign { act: 2 });
        assert_eq!(AreaKind::classify("G2_10_2"), AreaKind::Campaign { act: 2 });
        assert_eq!(AreaKind::classify("HideoutShoreline"), AreaKind::Hideout);
        assert_eq!(AreaKind::classify("HideoutVampireManor"), AreaKind::Hideout);
        assert_eq!(AreaKind::classify("Abyss_Hub"), AreaKind::Unknown);
        assert_eq!(AreaKind::classify("IncursionHub"), AreaKind::Unknown);
    }

    #[test]
    fn json_uses_kind_tag() {
        let e = GameEvent::AreaGenerated {
            level: 1,
            area_id: "G1_1".into(),
            seed: 7,
            area_kind: AreaKind::Campaign { act: 1 },
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"kind":"area_generated","level":1,"area_id":"G1_1","seed":7,"area_kind":{"kind":"campaign","act":1}}"#
        );
    }
}
