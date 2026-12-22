use crate::event::{AreaKind, GameEvent, LogRecord, LogTime, WhisperDirection};

/// One Client.txt line: `YYYY/MM/DD HH:MM:SS <tick> <hash> [LEVEL Client PID] <message>`.
/// None for lines that are not one of the `GameEvent`s.
pub fn parse_line(line: &str) -> Option<LogRecord> {
    let mut it = line.trim_end().splitn(5, ' ');
    let (date, clock, _tick, _hash, rest) = (it.next()?, it.next()?, it.next()?, it.next()?, it.next()?);
    let (head, message) = rest.strip_prefix('[')?.split_once("] ")?;
    Some(LogRecord { time: parse_time(date, clock)?, pid: head.rsplit(' ').next()?.parse().ok()?, event: parse_message(message)? })
}

/// Body of a system message (`: ...`). Chat starts with other characters, so other people's text never comes out of here.
pub fn system_message(line: &str) -> Option<&str> {
    line.trim_end().splitn(5, ' ').nth(4)?.strip_prefix('[')?.split_once("] ")?.1.strip_prefix(": ")
}

fn parse_time(date: &str, clock: &str) -> Option<LogTime> {
    let mut d = date.split('/');
    let mut c = clock.split(':');
    Some(LogTime {
        year: d.next()?.parse().ok()?,
        month: d.next()?.parse().ok()?,
        day: d.next()?.parse().ok()?,
        hour: c.next()?.parse().ok()?,
        minute: c.next()?.parse().ok()?,
        second: c.next()?.parse().ok()?,
    })
}

fn parse_message(msg: &str) -> Option<GameEvent> {
    if let Some(rest) = msg.strip_prefix("Generating level ") {
        let (level, rest) = rest.split_once(" area \"")?;
        let (area_id, seed) = rest.split_once("\" with seed ")?;
        return Some(GameEvent::AreaGenerated {
            level: level.parse().ok()?,
            area_kind: AreaKind::classify(area_id),
            area_id: area_id.into(),
            seed: seed.parse().ok()?,
        });
    }
    if let Some(address) = msg.strip_prefix("Connecting to instance server at ") {
        return Some(GameEvent::InstanceConnecting { address: address.into() });
    }
    if let Some(name) = msg.strip_prefix("[SCENE] Set Source [").and_then(|s| s.strip_suffix(']')) {
        // "(null)"/"(unknown)" are loading screens; "Act N" ("Ato N" in pt-BR) is the world map panel being opened
        let is_act_map = ["Act ", "Ato "].iter().any(|p| name.strip_prefix(p).is_some_and(|n| n.parse::<u8>().is_ok()));
        if name.starts_with('(') || is_act_map {
            return None;
        }
        return Some(GameEvent::AreaEntered { name: name.into() });
    }
    if let Some(w) = msg.strip_prefix('@') {
        return parse_whisper(w);
    }
    // system messages start with ": "; chat lines start with "#Name:", "$Name:" etc., so players can't fake these
    let body = msg.strip_prefix(": ")?;
    if let Some(character) = body.strip_suffix(" has been slain.") {
        return Some(GameEvent::Death { character: character.into() });
    }
    // the pt-BR client writes both "chegou ao nível" and "chegou no nível" (real log, 2026/12)
    let (who, level) = [") is now level ", ") chegou ao nível ", ") chegou no nível "].iter().find_map(|sep| body.split_once(sep))?;
    let (character, class) = who.split_once(" (")?;
    Some(GameEvent::LevelUp { character: character.into(), class: class.into(), level: level.parse().ok()? })
}

// `@From Name: msg` / `@To Name: msg`, seen in a real 1.0.0c log. UNVERIFIED: the `<GUILD>` prefix (PoE 1 format).
fn parse_whisper(w: &str) -> Option<GameEvent> {
    let (direction, rest) = match w.strip_prefix("From ") {
        Some(r) => (WhisperDirection::From, r),
        None => (WhisperDirection::To, w.strip_prefix("To ")?),
    };
    let (who, message) = rest.split_once(": ")?;
    let from = match who.strip_prefix('<') {
        Some(guilded) => guilded.split_once("> ")?.1,
        None => who,
    };
    Some(GameEvent::Whisper { direction, from: from.into(), message: message.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(line: &str) -> Option<GameEvent> {
        parse_line(line).map(|r| r.event)
    }

    // Lines copied from a real PoE 2 Client.txt (4.5.0b, 2026/05), names and IPs replaced.
    #[test]
    fn real_poe2_lines() {
        let r =
            parse_line(r#"2026/05/16 17:31:45 28749281 2caa22d2 [DEBUG Client 14152] Generating level 1 area "G1_1" with seed 434313249"#)
                .unwrap();
        assert_eq!(r.pid, 14152);
        assert_eq!(r.time, LogTime { year: 2026, month: 5, day: 16, hour: 17, minute: 31, second: 45 });
        assert_eq!(
            r.event,
            GameEvent::AreaGenerated { level: 1, area_id: "G1_1".into(), seed: 434313249, area_kind: AreaKind::Campaign { act: 1 } }
        );
        assert_eq!(
            ev("2026/05/16 17:31:45 28749140 91c6cce [INFO Client 14152] Connecting to instance server at 1.2.3.4:21360 "),
            Some(GameEvent::InstanceConnecting { address: "1.2.3.4:21360".into() })
        );
        assert_eq!(
            ev("2026/05/16 17:31:46 28749890 7fbd122e [INFO Client 14152] [SCENE] Set Source [The Riverbank]"),
            Some(GameEvent::AreaEntered { name: "The Riverbank".into() })
        );
        assert_eq!(
            ev("2026/05/16 17:34:18 28901859 3ef232c2 [INFO Client 14152] : Exile (Sorceress) is now level 2"),
            Some(GameEvent::LevelUp { character: "Exile".into(), class: "Sorceress".into(), level: 2 })
        );
        assert_eq!(
            ev("2026/05/19 11:45:25 152187125 3ef232c2 [INFO Client 6808] : Exile has been slain."),
            Some(GameEvent::Death { character: "Exile".into() })
        );
    }

    #[test]
    fn ignores_noise() {
        for line in [
            "2026/06/02 19:27:02 ***** LOG FILE OPENING *****",
            "2026/05/16 17:31:45 28749093 7fbd122e [INFO Client 14152] [SCENE] Set Source [(null)]",
            "2026/05/16 17:28:03 28527187 7fbd122e [INFO Client 14152] [SCENE] Set Source [(unknown)]",
            "2026/05/16 17:49:57 29840953 7fbd122e [INFO Client 14152] [SCENE] Set Source [Act 1]",
            "2026/05/16 17:32:00 28764046 3ef232c2 [INFO Client 14152] #Someone: Exile has been slain.",
            "2026/05/16 18:17:38 31502656 3ef232c2 [INFO Client 14152] : AFK mode is now OFF.",
            "",
        ] {
            assert_eq!(parse_line(line), None, "{line}");
        }
    }

    #[test]
    fn whispers_poe1_format() {
        assert_eq!(
            ev("2026/05/16 17:32:00 1 2 [INFO Client 1] @From <GUILD> Buyer: hi, I would like to buy"),
            Some(GameEvent::Whisper { direction: WhisperDirection::From, from: "Buyer".into(), message: "hi, I would like to buy".into() })
        );
        assert_eq!(
            ev("2026/05/16 17:32:00 1 2 [INFO Client 1] @To Seller: ty"),
            Some(GameEvent::Whisper { direction: WhisperDirection::To, from: "Seller".into(), message: "ty".into() })
        );
    }

    // Lines from a real 1.0.0c log with the client in pt-BR.
    #[test]
    fn pt_br_client() {
        for verb in ["ao", "no"] {
            assert_eq!(
                ev(&format!("2026/12/14 19:00:00 1 2 [INFO Client 1] : Exile (Atiradora) chegou {verb} nível 39")),
                Some(GameEvent::LevelUp { character: "Exile".into(), class: "Atiradora".into(), level: 39 })
            );
        }
        assert_eq!(ev("2026/12/14 19:00:00 1 2 [INFO Client 1] [SCENE] Set Source [Ato 3]"), None);
    }

    #[test]
    fn crlf_line() {
        assert!(ev("2026/05/19 11:45:25 1 2 [INFO Client 1] : Exile has been slain.\r").is_some());
    }
}

#[cfg(test)]
mod system_tests {
    #[test]
    fn only_system_messages() {
        let line = |body: &str| format!("2026/05/16 17:32:00 1 2 [INFO Client 1] {body}");
        assert_eq!(super::system_message(&line(": 2 Items identified")), Some("2 Items identified"));
        for chat in ["#Alguem: : oi", "@From Alguem: : oi", "$Alguem: vendo"] {
            assert_eq!(super::system_message(&line(chat)), None, "{chat}");
        }
    }
}
