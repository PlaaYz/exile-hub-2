//! Lógica do app que não depende da janela: configurações, dados embutidos com override,
//! User-Agent e relatório de bug.
use std::path::Path;

use eh2_bosses::Bosses;
use eh2_campaign::Route;
use eh2_core::{GameEvent, LogRecord};
use eh2_endgame::EndgameData;
use serde::{Deserialize, Serialize};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RECENT_EVENTS: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    /// Pasta do jogo ou o próprio Client.txt; vazio = procurar sozinho.
    pub log_path: String,
    /// Nome do personagem: o log não diz qual é o seu; vazio = conta level up e morte de qualquer um.
    pub character: String,
    /// Janela sempre por cima das outras.
    pub on_top: bool,
    /// Esconde passos e bônus até clicar.
    pub no_spoiler: bool,
    /// Ctrl+Shift+H mostra ou esconde a janela.
    pub hotkey: bool,
    /// Aviso do Windows ao entrar numa zona da campanha.
    pub notify: bool,
}

impl Settings {
    /// Arquivo ausente ou inválido = padrão (o usuário não perde a janela por causa de um JSON quebrado);
    /// o ilegível fica guardado em `.corrompido` e vai para o log de erros.
    pub fn load(path: &Path) -> Self {
        crate::store::read_json(path).unwrap_or_else(|e| {
            crate::log_error(&e);
            Self::default()
        })
    }
}

/// Level up ou morte de outro jogador (grupo, gente na área), que não deve mexer nos trackers.
pub fn is_other_player(event: &GameEvent, me: &str) -> bool {
    let me = me.trim();
    match event {
        GameEvent::LevelUp { character, .. } | GameEvent::Death { character } => {
            !me.is_empty() && character.to_lowercase() != me.to_lowercase()
        }
        _ => false,
    }
}

/// Só nome e versão: nada do usuário vai nos downloads.
pub fn user_agent() -> String {
    format!("ExileHub2/{APP_VERSION}")
}

/// (esquema, host com porta, caminho) de uma URL absoluta; `None` se não for http/https.
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    (!host.is_empty()).then_some((scheme, host, &rest[end..]))
}

/// Destino de um redirecionamento, só se ficar no mesmo esquema e no mesmo host (subdomínio conta como outro host).
/// Resolve `Location` relativo (`/x`, `x`, `//host/x`).
pub fn same_host_redirect(from: &str, location: &str) -> Result<String, String> {
    let refuse = || format!("O link redirecionou para outro site ({location}); o app não baixa de lá.");
    let (scheme, host, path) = split_url(from).ok_or_else(refuse)?;
    let location = location.trim();
    let target = if location.is_empty() {
        return Err("Redirecionamento sem destino.".into());
    } else if location.starts_with("//") {
        format!("{scheme}:{location}")
    } else if location.contains("://") {
        location.to_owned()
    } else if location.starts_with('/') {
        format!("{scheme}://{host}{location}")
    } else {
        let path = path.split(['?', '#']).next().unwrap_or("");
        let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
        format!("{scheme}://{host}{dir}{location}")
    };
    match split_url(&target) {
        Some((s, h, _)) if s.eq_ignore_ascii_case(scheme) && h.eq_ignore_ascii_case(host) => Ok(target),
        _ => Err(refuse()),
    }
}

/// Um arquivo de dados: o texto embutido no binário e de onde veio.
pub struct Loaded<T> {
    pub value: T,
    pub overridden: bool,
}

/// Ordem dos dados: campo `revision` do JSON (os formatos de `game_version` não são comparáveis). Sem campo = 0.
pub fn revision(text: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v["revision"].as_u64()).unwrap_or(0)
}

/// `<dir>/<nome>` vale se carregar sem erro e for mais novo que o embutido (mesma revisão: vale o embutido, que veio com o release); senão fica o embutido.
pub fn load_data<T, E: std::fmt::Display>(
    dir: &Path,
    name: &str,
    embedded: &str,
    parse: fn(&str) -> Result<T, E>,
) -> Result<Loaded<T>, String> {
    let local = std::fs::read_to_string(dir.join(name)).ok().filter(|t| revision(t) > revision(embedded));
    if let Some(v) = local.and_then(|t| parse(&t).ok()) {
        return Ok(Loaded { value: v, overridden: true });
    }
    parse(embedded).map(|value| Loaded { value, overridden: false }).map_err(|e| format!("{name} embutido: {e}"))
}

pub const CAMPAIGN_JSON: &str = include_str!("../../../../data/campaign.json");
pub const ENDGAME_JSON: &str = include_str!("../../../../data/endgame.json");
pub const BOSSES_JSON: &str = include_str!("../../../../data/bosses.json");

/// De onde o app baixa os `data/*.json` novos (regra 3: dados novos sem release).
pub const DATA_URL: &str = "https://raw.githubusercontent.com/PlaaYz/exile-hub-2/main/data/";

/// `game_version` de um arquivo de dados, validado com o mesmo parser do `load_all`.
fn data_version(name: &str, text: &str) -> Result<String, String> {
    let e = |e: &dyn std::fmt::Display| format!("{name}: {e}");
    match name {
        "campaign.json" => Route::from_json(text).map(|v| v.game_version).map_err(|x| e(&x)),
        "endgame.json" => EndgameData::from_json(text).map(|v| v.game_version).map_err(|x| e(&x)),
        "bosses.json" => Bosses::from_json(text).map(|v| v.game_version).map_err(|x| e(&x)),
        _ => Err(format!("{name}: arquivo de dados desconhecido")),
    }
}

/// A revisão que a próxima abertura usaria: a maior entre a cópia local e a embutida.
pub fn current_revision(dir: &Path, name: &str) -> u64 {
    let embedded = match name {
        "campaign.json" => CAMPAIGN_JSON,
        "endgame.json" => ENDGAME_JSON,
        _ => BOSSES_JSON,
    };
    // uma cópia local que não carrega não conta: senão ela travaria as atualizações desse arquivo
    let local = std::fs::read_to_string(dir.join(name)).ok().filter(|t| data_version(name, t).is_ok());
    local.map_or(0, |t| revision(&t)).max(revision(embedded))
}

/// Grava o arquivo baixado? Só se parsear e tiver `revision` maior que a atual. Devolve o `game_version` novo.
pub fn data_to_write(name: &str, text: &str, current: u64) -> Option<String> {
    data_version(name, text).ok().filter(|_| revision(text) > current)
}

/// O que muda entre duas builds: gemas que só uma tem e slots com itens diferentes.
pub fn compare_builds(a: &eh2_builds::Build, b: &eh2_builds::Build) -> serde_json::Value {
    let gems = |x: &eh2_builds::Build| -> std::collections::BTreeSet<String> {
        x.skill_groups
            .iter()
            .filter(|g| g.enabled)
            .flat_map(|g| &g.gems)
            .filter(|g| g.enabled)
            .map(|g| format!("{} (nível {}, {}%)", g.name, g.level, g.quality))
            .collect()
    };
    let items = |x: &eh2_builds::Build| -> std::collections::BTreeMap<String, String> {
        x.items.iter().map(|i| (i.slot.clone(), i.text.clone())).collect()
    };
    let (ga, gb, ia, ib) = (gems(a), gems(b), items(a), items(b));
    let slots: std::collections::BTreeSet<&String> = ia.keys().chain(ib.keys()).filter(|s| ia.get(*s) != ib.get(*s)).collect();
    let title = |t: Option<&String>| t.and_then(|t| eh2_core::parse_item_text(t)).map(|i| i.name.unwrap_or(i.base));
    serde_json::json!({
        "only_a": ga.difference(&gb).collect::<Vec<_>>(),
        "only_b": gb.difference(&ga).collect::<Vec<_>>(),
        "items": slots.iter().map(|s| serde_json::json!({ "slot": s, "a": title(ia.get(*s)), "b": title(ib.get(*s)) })).collect::<Vec<_>>(),
    })
}

/// CSV para o Excel em português: `;` e BOM.
pub fn maps_csv(history: &[serde_json::Value]) -> String {
    let mut out = String::from("\u{feff}data;hora;mapa;nivel;tier;segundos;mortes\r\n");
    for m in history {
        let t = &m["started"];
        let name = m["name"].as_str().or(m["area_id"].as_str()).unwrap_or("");
        // um nome começando com =+-@ viraria fórmula
        let name = if name.starts_with(['=', '+', '-', '@']) { format!("'{name}") } else { name.to_owned() };
        out += &format!(
            "{:04}-{:02}-{:02};{:02}:{:02};{};{};{};{};{}\r\n",
            t["year"].as_u64().unwrap_or(0),
            t["month"].as_u64().unwrap_or(0),
            t["day"].as_u64().unwrap_or(0),
            t["hour"].as_u64().unwrap_or(0),
            t["minute"].as_u64().unwrap_or(0),
            name.replace(';', ","),
            m["area_level"],
            m["tier"].as_u64().map(|v| v.to_string()).unwrap_or_default(),
            m["duration_secs"],
            m["deaths"],
        );
    }
    out
}

/// `AAAA-MM-DD HH:MM:SS` UTC de um instante Unix (calendário de Howard Hinnant).
pub fn utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

/// O arquivo de erros não cresce sem fim: passando do teto, fica a metade mais nova.
const LOG_MAX: usize = 128 * 1024;

pub fn append_log(path: &Path, line: &str) {
    // thread do log, atualização e bandeja podem falhar juntas
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut text = std::fs::read_to_string(path).unwrap_or_default();
    text += line;
    text.push('\n');
    if text.len() > LOG_MAX {
        let mut from = text.len() - LOG_MAX / 2;
        while !text.is_char_boundary(from) {
            from += 1;
        }
        text.drain(..from);
    }
    let _ = std::fs::write(path, text);
}

pub struct GameData {
    pub route: Route,
    pub endgame: EndgameData,
    pub bosses: Bosses,
    /// (arquivo, game_version, veio do override)
    pub versions: Vec<(String, String, bool)>,
}

impl GameData {
    /// A área está em algum dos arquivos de dados.
    pub fn knows(&self, id: &str) -> bool {
        let id = id.strip_suffix("_Quest").unwrap_or(id);
        self.route.acts.iter().flat_map(|a| &a.zones).any(|z| z.area_id == id)
            || self.endgame.map(id).is_some()
            || self.bosses.pinnacles.iter().any(|p| p.area_id == id)
    }
}

pub fn load_all(dir: &Path) -> Result<GameData, String> {
    let c = load_data(dir, "campaign.json", CAMPAIGN_JSON, Route::from_json)?;
    let e = load_data(dir, "endgame.json", ENDGAME_JSON, EndgameData::from_json)?;
    let b = load_data(dir, "bosses.json", BOSSES_JSON, Bosses::from_json)?;
    let versions = vec![
        ("campaign.json".into(), c.value.game_version.clone(), c.overridden),
        ("endgame.json".into(), e.value.game_version.clone(), e.overridden),
        ("bosses.json".into(), b.value.game_version.clone(), b.overridden),
    ];
    Ok(GameData { route: c.value, endgame: e.value, bosses: b.value, versions })
}

/// Texto do relatório: versão do app, versão de cada dado e os últimos eventos reconhecidos, sem whisper.
pub fn bug_report<'a>(versions: &[(String, String, bool)], records: impl IntoIterator<Item = &'a LogRecord>) -> String {
    let mut out = format!("Exile Hub 2 — relatório de bug\nVersão do app: {APP_VERSION}\n\nDados:\n");
    for (name, version, overridden) in versions {
        out += &format!("  {name}: {version}{}\n", if *overridden { " (cópia local)" } else { "" });
    }
    let events: Vec<&LogRecord> = records.into_iter().filter(|r| !matches!(r.event, GameEvent::Whisper { .. })).collect();
    let skip = events.len().saturating_sub(RECENT_EVENTS);
    out += &format!("\nÚltimos eventos do log ({}):\n", events.len() - skip);
    for r in &events[skip..] {
        // nomes de personagem (seus e de terceiros) não saem no relatório
        let mut r = (*r).clone();
        if let GameEvent::LevelUp { character, .. } | GameEvent::Death { character } = &mut r.event {
            *character = "Exile".into();
        }
        out += &serde_json::to_string(&r).unwrap_or_default();
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_local_data_file_does_not_block_updates() {
        let dir = std::env::temp_dir().join(format!("eh2-rev-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shipped = current_revision(&dir, "bosses.json");
        std::fs::write(dir.join("bosses.json"), format!(r#"{{"revision": {}}}"#, shipped + 9)).unwrap();
        assert_eq!(current_revision(&dir, "bosses.json"), shipped);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    use eh2_core::{LogTime, WhisperDirection};

    fn rec(event: GameEvent) -> LogRecord {
        LogRecord { time: LogTime { year: 2026, month: 6, day: 1, hour: 10, minute: 0, second: 0 }, pid: 1, event }
    }

    #[test]
    fn embedded_data_parses() {
        let d = load_all(Path::new("this-dir-does-not-exist")).unwrap();
        assert!(d.versions.iter().all(|(_, v, o)| !v.is_empty() && !o));
    }

    #[test]
    fn invalid_override_falls_back_to_embedded() {
        let dir = std::env::temp_dir().join(format!("eh2-app-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("campaign.json"), "{ quebrado").unwrap();
        let mut valid: serde_json::Value = serde_json::from_str(BOSSES_JSON).unwrap();
        valid["game_version"] = "teste-local".into();
        valid["revision"] = (revision(BOSSES_JSON) + 1).into();
        std::fs::write(dir.join("bosses.json"), valid.to_string()).unwrap();
        let d = load_all(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let d = d.unwrap();
        assert!(!d.versions[0].2, "override inválido não vale");
        assert_eq!(d.route.game_version, Route::from_json(CAMPAIGN_JSON).unwrap().game_version);
        assert_eq!((d.versions[2].1.as_str(), d.versions[2].2), ("teste-local", true));
    }

    #[test]
    fn redirect_only_to_same_host() {
        let from = "https://pobb.in/pob/abc";
        assert_eq!(same_host_redirect(from, "https://pobb.in/pob/abc/raw").unwrap(), "https://pobb.in/pob/abc/raw");
        assert_eq!(same_host_redirect(from, "https://POBB.in/x").unwrap(), "https://POBB.in/x");
        assert_eq!(same_host_redirect(from, "/raw/abc").unwrap(), "https://pobb.in/raw/abc");
        assert_eq!(same_host_redirect(from, "raw").unwrap(), "https://pobb.in/pob/raw");
        assert_eq!(same_host_redirect(from, "//pobb.in/y").unwrap(), "https://pobb.in/y");
        assert!(same_host_redirect(from, "https://evil.example/abc").is_err());
        assert!(same_host_redirect(from, "//evil.example/abc").is_err());
        assert!(same_host_redirect(from, "http://pobb.in/pob/abc").is_err(), "http vs https é outra origem");
        assert!(same_host_redirect(from, "https://cdn.pobb.in/abc").is_err(), "subdomínio é outro host");
        assert!(same_host_redirect(from, "https://pobb.in.evil.example/").is_err());
        assert!(same_host_redirect(from, "ftp://pobb.in/abc").is_err());
        assert!(same_host_redirect(from, "").is_err());
    }

    #[test]
    fn bug_report_drops_whispers_and_keeps_last_50() {
        let mut recs: Vec<LogRecord> =
            (1..=60).map(|l| rec(GameEvent::LevelUp { character: "Exile".into(), class: "Sorceress".into(), level: l })).collect();
        recs.push(rec(GameEvent::Whisper { direction: WhisperDirection::From, from: "Outro".into(), message: "segredo".into() }));
        let text = bug_report(&[("campaign.json".into(), "4.5.0b".into(), false)], &recs);
        assert!(text.contains(APP_VERSION) && text.contains("campaign.json: 4.5.0b"));
        assert!(!text.contains("segredo") && !text.contains("whisper"));
        assert!(text.contains("Últimos eventos do log (50)"));
        assert!(text.contains("\"level\":60") && !text.contains("\"level\":10}"));
    }

    #[test]
    fn downloaded_data_written_only_if_valid_and_newer() {
        let cur = revision(BOSSES_JSON);
        let with = |rev: u64| {
            let mut v: serde_json::Value = serde_json::from_str(BOSSES_JSON).unwrap();
            v["revision"] = rev.into();
            v.to_string()
        };
        assert_eq!(data_to_write("bosses.json", "{ quebrado", cur), None, "inválido não grava");
        assert_eq!(data_to_write("bosses.json", CAMPAIGN_JSON, 0), None, "outro formato não grava");
        assert_eq!(data_to_write("bosses.json", &with(cur), cur), None, "mesma revisão não grava");
        assert_eq!(data_to_write("bosses.json", &with(0), cur), None, "mais velho não grava");
        assert!(data_to_write("bosses.json", &with(cur + 1), cur).is_some(), "mais novo grava");
        assert_eq!(data_to_write("outro.json", BOSSES_JSON, 0), None);
    }

    #[test]
    fn older_local_copy_loses_to_embedded() {
        let dir = std::env::temp_dir().join(format!("eh2-app-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut old: serde_json::Value = serde_json::from_str(BOSSES_JSON).unwrap();
        old["revision"] = revision(BOSSES_JSON).into();
        old["game_version"] = "velho".into();
        std::fs::write(dir.join("bosses.json"), old.to_string()).unwrap();
        let d = load_all(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!d.unwrap().versions[2].2);
    }

    #[test]
    fn other_players_are_ignored_only_when_the_character_is_set() {
        let death = GameEvent::Death { character: "Outro".into() };
        assert!(is_other_player(&death, "Exile"));
        assert!(!is_other_player(&death, " outro "));
        assert!(!is_other_player(&death, ""));
        assert!(!is_other_player(&GameEvent::AreaEntered { name: "x".into() }, "Exile"));
        let text = bug_report(&[], &[rec(death)]);
        assert!(!text.contains("Outro"));
    }

    #[test]
    fn settings_default_and_broken_file() {
        let s = Settings::load(Path::new("nao-existe.json"));
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn csv_dates_and_log_cap() {
        let m = serde_json::json!({ "started": { "year": 2026, "month": 5, "day": 19, "hour": 9, "minute": 5 }, "area_id": "=x", "name": null, "area_level": 79, "tier": null, "duration_secs": 60, "deaths": 1 });
        assert!(maps_csv(&[m]).ends_with("2026-05-19;09:05;'=x;79;;60;1\r\n"));
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(1_767_225_600 + 3661), "2026-01-01 01:01:01");
        let file = std::env::temp_dir().join(format!("eh2-log-{}.txt", std::process::id()));
        for _ in 0..3000 {
            append_log(&file, &"é".repeat(40));
        }
        assert!(std::fs::metadata(&file).unwrap().len() < LOG_MAX as u64 + 100);
        std::fs::remove_file(file).unwrap();
    }
}
