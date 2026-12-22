//! O que o app lembra entre aberturas: progresso e histórico por personagem, e as builds importadas.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use eh2_bosses::BossTracker;
use eh2_campaign::CampaignTracker;
use eh2_core::{LogRecord, Module};
use eh2_endgame::MapTracker;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::logic::{self, GameData};

/// Até onde o log já foi contado: segundo do último evento e quantos eventos daquele segundo.
/// Reler a sessão ao abrir pula esses, então nada é contado duas vezes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    pub secs: i64,
    pub n: u32,
    /// Processo do jogo que escreveu o evento; 0 = salvo por uma versão que não guardava.
    pub pid: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub campaign: eh2_campaign::Saved,
    pub endgame: eh2_endgame::Saved,
    pub bosses: eh2_bosses::Saved,
    pub cursor: Cursor,
}

/// `history.json`. Chave = nome do personagem em minúsculas; "" enquanto não há nome nas configurações.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub characters: BTreeMap<String, Saved>,
    pub active: String,
    /// O que o usuário marcou; fica fora de `Saved`, que os trackers regravam a cada evento.
    pub profiles: BTreeMap<String, Profile>,
    pub unknown_areas: Vec<UnknownArea>,
    /// Textos dos últimos waystones lidos, o mais novo primeiro.
    pub waystones: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// O nome como foi digitado (a chave é em minúsculas).
    pub display: String,
    /// Chaves dos passos e bônus marcados.
    pub done: BTreeSet<String>,
    pub build: Option<u64>,
    /// Waystone anotado num mapa (`area_id:seed`).
    pub map_notes: BTreeMap<String, MapNote>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MapNote {
    pub tier: u8,
    pub mods: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UnknownArea {
    pub id: String,
    pub name: String,
}

const UNKNOWN_AREAS_MAX: usize = 100;
const WAYSTONES_MAX: usize = 10;
const MAP_NOTES_MAX: usize = 100;

impl Store {
    /// O estado do personagem `name`, que passa a ser o ativo.
    pub fn switch(&mut self, name: &str) -> Saved {
        let typed = name.trim().to_owned();
        let name = typed.to_lowercase();
        if name != self.active {
            let read_until = self.characters.get(&self.active).map(|s| s.cursor).unwrap_or_default();
            if self.active.is_empty() && !self.characters.contains_key(&name) {
                // primeiro nome digitado: o que já foi contado é dele
                if let Some(s) = self.characters.remove("") {
                    self.characters.insert(name.clone(), s);
                }
                if let Some(p) = self.profiles.remove("") {
                    self.profiles.insert(name.clone(), p);
                }
            } else {
                // o que o outro personagem jogou não vira deste; o tempo parado não conta como mapa nem luta
                let s = self.characters.entry(name.clone()).or_default();
                s.cursor = s.cursor.max(read_until);
                s.endgame.pid = 0;
                s.bosses.pid = 0;
            }
            self.active = name;
        }
        if !typed.is_empty() {
            self.profile().display = typed;
        }
        self.characters.get(&self.active).cloned().unwrap_or_default()
    }

    pub fn profile(&mut self) -> &mut Profile {
        self.profiles.entry(self.active.clone()).or_default()
    }

    /// Os nomes já usados, como foram digitados.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.characters.keys().chain(self.profiles.keys()).filter(|k| !k.is_empty()).cloned().collect();
        names.sort();
        names.dedup();
        names
            .iter()
            .map(|k| self.profiles.get(k).map(|p| p.display.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| k.clone()))
            .collect()
    }

    pub fn profile_view(&mut self) -> serde_json::Value {
        let names = self.names();
        serde_json::json!({ "profile": self.profile(), "characters": names, "waystones": self.waystones, "unknown_areas": self.unknown_areas })
    }

    /// `true` se a área ainda não estava na lista.
    pub fn add_unknown_area(&mut self, id: String, name: String) -> bool {
        if self.unknown_areas.iter().any(|a| a.id == id) {
            return false;
        }
        if self.unknown_areas.len() == UNKNOWN_AREAS_MAX {
            self.unknown_areas.remove(0);
        }
        self.unknown_areas.push(UnknownArea { id, name });
        true
    }

    pub fn add_waystone(&mut self, text: &str) {
        self.waystones.retain(|w| w != text);
        self.waystones.insert(0, text.to_owned());
        self.waystones.truncate(WAYSTONES_MAX);
    }

    pub fn note_map(&mut self, key: String, note: MapNote) {
        let notes = &mut self.profile().map_notes;
        notes.insert(key, note);
        while notes.len() > MAP_NOTES_MAX {
            notes.pop_first();
        }
    }

    pub fn put(&mut self, saved: Saved) {
        self.characters.insert(self.active.clone(), saved);
    }
}

pub struct Trackers {
    pub campaign: CampaignTracker,
    pub endgame: MapTracker,
    pub bosses: BossTracker,
    cursor: Cursor,
    /// Eventos do segundo do cursor que a releitura ainda vai pular.
    repeated: u32,
    /// A releitura já passou do que estava salvo: daqui em diante tudo conta, mesmo se o relógio voltar.
    caught_up: bool,
}

impl Trackers {
    pub fn new(data: &GameData, saved: Saved) -> Self {
        let mut t = Self {
            campaign: CampaignTracker::new(data.route.clone()),
            endgame: MapTracker::new(data.endgame.clone()),
            bosses: BossTracker::new(data.bosses.clone()),
            cursor: saved.cursor,
            repeated: saved.cursor.n,
            caught_up: false,
        };
        t.campaign.restore(saved.campaign);
        t.endgame.restore(saved.endgame);
        t.bosses.restore(saved.bosses);
        t
    }

    /// `me` = nome do personagem nas configurações.
    pub fn apply(&mut self, record: &LogRecord, me: &str) {
        let secs = record.time.seconds();
        // outro processo é um jogo aberto depois do que foi salvo, mesmo com o relógio mais cedo
        let new_game = self.cursor.pid != 0 && record.pid != self.cursor.pid;
        if !self.caught_up && !new_game {
            if secs < self.cursor.secs {
                return;
            }
            if secs == self.cursor.secs && self.repeated > 0 {
                self.repeated -= 1;
                return;
            }
        }
        self.caught_up = true;
        // o cursor é o maior horário já contado deste jogo: relógio que volta não faz contar de novo ao reabrir
        if new_game || secs > self.cursor.secs {
            self.cursor = Cursor { secs, n: 1, pid: record.pid };
        } else if secs == self.cursor.secs {
            self.cursor.n += 1;
            self.cursor.pid = record.pid;
        }
        if logic::is_other_player(&record.event, me) {
            return;
        }
        self.campaign.on_event(record);
        self.endgame.on_event(record);
        self.bosses.on_event(record);
    }

    pub fn save(&self) -> Saved {
        Saved { campaign: self.campaign.save(), endgame: self.endgame.save(), bosses: self.bosses.save(), cursor: self.cursor }
    }
}

/// Arquivo ausente = vazio. Ilegível ou corrompido: copia para `<nome>.corrompido` e começa do zero.
/// `Err` = nem a cópia deu certo, e então o original não pode ser gravado por cima nesta sessão.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let read = std::fs::read(path);
    if matches!(&read, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(T::default());
    }
    if let Some(v) = read.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        return Ok(v);
    }
    std::fs::copy(path, path.with_extension("corrompido")).map_err(|e| format!("Não deu para ler nem copiar {}: {e}", path.display()))?;
    Ok(T::default())
}

/// Grava num `.tmp` e renomeia: fechar no meio não deixa arquivo pela metade.
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("Não deu para gravar {}: {e}", path.display()))
}

/// `builds.json`: as builds importadas, guardadas como XML (o link pode sumir).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildList {
    pub builds: Vec<SavedBuild>,
    /// A última aberta.
    pub last: Option<u64>,
    /// Ids não se repetem, mesmo depois de remover a última build.
    pub next_id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedBuild {
    pub id: u64,
    pub name: String,
    pub xml: String,
    /// Gemas marcadas como prontas (`grupo-posição`).
    #[serde(default)]
    pub done_gems: BTreeSet<String>,
}

impl BuildList {
    /// Guarda (ou reaproveita, se o XML for o mesmo) e marca como a última.
    pub fn add(&mut self, name: String, xml: String) -> u64 {
        let id = match self.builds.iter().find(|b| b.xml == xml) {
            Some(b) => b.id,
            None => {
                let id = self.next_id.max(self.builds.iter().map(|b| b.id).max().unwrap_or(0) + 1);
                self.next_id = id + 1;
                self.builds.push(SavedBuild { id, name, xml, done_gems: BTreeSet::new() });
                id
            }
        };
        self.last = Some(id);
        id
    }

    pub fn remove(&mut self, id: u64) {
        self.builds.retain(|b| b.id != id);
        if self.last == Some(id) {
            self.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eh2_core::parse_line;

    /// Sessão sintética no formato real: campanha, um mapa com morte, um pinnacle.
    const LOG: &str = include_str!("replay.txt");

    fn data() -> GameData {
        logic::load_all(Path::new("this-dir-does-not-exist")).unwrap()
    }

    fn feed(t: &mut Trackers, me: &str) {
        LOG.lines().filter_map(parse_line).for_each(|r| t.apply(&r, me));
    }

    #[test]
    fn replay_through_the_three_trackers_and_twice_counts_once() {
        let data = data();
        let mut t = Trackers::new(&data, Saved::default());
        feed(&mut t, "Exile");
        let (c, e, b) = (t.campaign.state(), t.endgame.state(), t.bosses.state());
        assert_eq!(c.zone.as_ref().map(|z| z.area_id.as_str()), Some("G1_2"));
        assert_eq!(c.character_level, Some(3));
        assert_eq!(e.history.len(), 1);
        assert_eq!(e.history[0].deaths, 1);
        assert_eq!(b.history.len(), 1);
        // reabrir o app relê a mesma sessão por cima do que foi salvo
        let mut again = Trackers::new(&data, t.save());
        feed(&mut again, "Exile");
        assert_eq!((again.campaign.state(), again.endgame.state(), again.bosses.state()), (c, e, b));
    }

    #[test]
    fn changing_character_does_not_mix_histories() {
        let data = data();
        let mut store = Store::default();
        let mut t = Trackers::new(&data, store.switch(""));
        feed(&mut t, "");
        store.put(t.save());
        // o primeiro nome herda o que já foi contado
        assert_eq!(store.switch("Exile").endgame.history.len(), 1);
        // outro nome começa vazio e a releitura não lhe dá os mapas do primeiro, nem depois de reabrir
        for _ in 0..2 {
            let mut other = Trackers::new(&data, store.switch("Outro"));
            feed(&mut other, "Outro");
            assert!(other.endgame.state().history.is_empty());
            store.put(other.save());
        }
        assert_eq!(store.switch("Exile").endgame.history.len(), 1);
    }

    #[test]
    fn clock_going_back_loses_nothing_and_counts_once() {
        let data = data();
        let line = |pid: u32, time: &str, area: &str| {
            parse_line(&format!("2026/05/19 {time} 1 2 [DEBUG Client {pid}] Generating level 79 area \"{area}\" with seed 1")).unwrap()
        };
        let session = [line(1, "23:00:00", "MapWoodland"), line(1, "22:10:00", "G_Endgame_Town"), line(1, "22:11:00", "MapMezzanine")];
        let mut t = Trackers::new(&data, Saved::default());
        session.iter().for_each(|r| t.apply(r, ""));
        assert_eq!(t.endgame.state().history.len(), 1);
        // reabrir relê a sessão inteira, com o relógio voltando no meio
        let mut again = Trackers::new(&data, t.save());
        session.iter().for_each(|r| again.apply(r, ""));
        assert_eq!(again.endgame.state(), t.endgame.state());
        // jogo aberto de novo com o relógio mais cedo que o já contado
        again.apply(&line(2, "08:00:00", "MapWoodland"), "");
        assert_eq!(again.endgame.state().history.len(), 2);
    }

    #[test]
    fn files_saved_by_older_versions_still_load() {
        for text in [include_str!("fixtures/history-0.4.0.json"), include_str!("fixtures/history-0.4.1.json")] {
            let mut store: Store = serde_json::from_str(text).unwrap();
            let saved = store.switch("Exile");
            assert_eq!((saved.endgame.history.len(), saved.bosses.history.len()), (1, 1));
        }
        let builds: BuildList = serde_json::from_str(include_str!("fixtures/builds-0.4.1.json")).unwrap();
        assert_eq!(builds.builds.len(), 1);
    }

    /// A tela lê estes campos: renomear um sem perceber quebra a janela.
    #[test]
    fn state_fields_the_window_reads() {
        let data = data();
        let mut t = Trackers::new(&data, Saved::default());
        feed(&mut t, "Exile");
        let keys = |v: serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        assert_eq!(
            keys(serde_json::to_value(t.campaign.state()).unwrap()),
            "act act_bonuses act_zones acts area_level character_level level_gap location next_zone zone"
        );
        assert_eq!(keys(serde_json::to_value(t.endgame.state()).unwrap()), "by_map current days history in_map summary");
        assert_eq!(keys(serde_json::to_value(t.bosses.state()).unwrap()), "current history in_arena per_boss summary");
    }

    #[test]
    fn marks_survive_tracker_saves_and_ids_are_not_reused() {
        let mut store = Store::default();
        store.switch("");
        store.profile().done.insert("G1_1|x".into());
        store.switch("Exile");
        store.put(Saved::default());
        assert!(store.profile().done.contains("G1_1|x"));
        assert_eq!(store.names(), ["Exile"]);
        let mut l = BuildList::default();
        let a = l.add("a".into(), "<a/>".into());
        l.remove(a);
        assert_ne!(l.add("b".into(), "<b/>".into()), a);
    }

    #[test]
    fn corrupted_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("eh2-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("history.json");
        std::fs::write(&file, "{ quebrado").unwrap();
        assert!(read_json::<Store>(&file).unwrap().characters.is_empty());
        assert_eq!(std::fs::read_to_string(dir.join("history.corrompido")).unwrap(), "{ quebrado");
        write_json(&file, &Store::default()).unwrap();
        assert!(read_json::<Store>(&file).unwrap().active.is_empty());
        // bytes que não são texto também são guardados antes de recomeçar
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(read_json::<Store>(&file).unwrap().characters.is_empty());
        assert_eq!(std::fs::read(dir.join("history.corrompido")).unwrap(), [0xff, 0xfe]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn builds_are_not_duplicated() {
        let mut l = BuildList::default();
        let a = l.add("a".into(), "<a/>".into());
        let b = l.add("b".into(), "<b/>".into());
        assert_eq!(l.add("a".into(), "<a/>".into()), a);
        assert_eq!((l.builds.len(), l.last), (2, Some(a)));
        l.remove(a);
        assert_eq!((l.builds[0].id, l.last), (b, None));
    }
}
