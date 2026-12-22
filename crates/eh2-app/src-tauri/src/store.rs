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
/// Até onde o log já foi contado.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    /// Primeira linha do Client.txt; vazio = salvo por uma versão que só guardava o horário.
    pub file: String,
    /// Posição logo depois da última linha contada.
    pub offset: u64,
    /// Horário e processo dessa linha: valem quando o arquivo é outro.
    pub secs: i64,
    pub pid: u32,
}

/// O estado de um personagem antes de qualquer linha da sessão do jogo, para reprocessar.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Base {
    pub session: String,
    pub saved: Saved,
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
    pub bases: BTreeMap<String, Base>,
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
    /// Jornada encerrada: não aparece na lista de personagens.
    pub archived: bool,
    /// Nome que o personagem arquivado tinha.
    pub original: String,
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
const MAP_NOTES_MAX: usize = 200;
const HISTORY_MAX: usize = 100;

impl Store {
    /// O estado do personagem `name`, que passa a ser o ativo.
    pub fn switch(&mut self, name: &str) -> Saved {
        let typed = name.trim().to_owned();
        let name = typed.to_lowercase();
        if name != self.active {
            let read_until = self.characters.get(&self.active).map(|s| s.cursor.clone()).unwrap_or_default();
            // o ponto de partida de antes da troca incluiria o que o outro jogou
            self.bases.remove(&name);
            if self.active.is_empty() && !self.characters.contains_key(&name) {
                // primeiro nome digitado: o que já foi contado é dele
                if let Some(s) = self.characters.remove("") {
                    self.characters.insert(name.clone(), s);
                }
                if let Some(p) = self.profiles.remove("") {
                    self.profiles.insert(name.clone(), p);
                }
                if let Some(b) = self.bases.remove("") {
                    self.bases.insert(name.clone(), b);
                }
            } else {
                // o que o outro personagem jogou não vira deste; o tempo parado não conta como mapa nem luta
                let s = self.characters.entry(name.clone()).or_default();
                if read_until.offset > 0 || read_until.secs > 0 {
                    s.cursor = read_until;
                }
                s.endgame.pid = 0;
                s.bosses.pid = 0;
            }
            self.active = name;
        }
        if !typed.is_empty() {
            let profile = self.profile();
            profile.display = typed;
            profile.archived = false;
        }
        self.characters.get(&self.active).cloned().unwrap_or_default()
    }

    pub fn profile(&mut self) -> &mut Profile {
        self.profiles.entry(self.active.clone()).or_default()
    }

    /// Os nomes já usados, como foram digitados.
    pub fn names(&self) -> Vec<String> {
        self.listed(false)
    }

    fn listed(&self, archived: bool) -> Vec<String> {
        let mut names: Vec<&String> = self.characters.keys().chain(self.profiles.keys()).filter(|k| !k.is_empty()).collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter(|k| self.profiles.get(*k).is_some_and(|p| p.archived) == archived)
            .map(|k| self.profiles.get(k).map(|p| p.display.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| k.clone()))
            .collect()
    }

    /// Encerra a jornada do personagem atual: o que ele tem vai para "nome (arquivado data)" e o nome começa do zero,
    /// a partir de onde o log já foi lido.
    pub fn archive(&mut self, date: &str) -> Result<String, String> {
        if self.active.is_empty() {
            return Err("Digite o nome do personagem antes de arquivar.".into());
        }
        if self.profile().archived {
            return Err("Essa jornada já está arquivada.".into());
        }
        let display = self.profile().display.clone();
        let mut title = format!("{display} (arquivado {date})");
        let mut n = 1;
        while self.characters.contains_key(&title.to_lowercase()) || self.profiles.contains_key(&title.to_lowercase()) {
            n += 1;
            title = format!("{display} (arquivado {date} {n})");
        }
        let key = title.to_lowercase();
        let old = self.characters.remove(&self.active).unwrap_or_default();
        let fresh = Saved { cursor: old.cursor.clone(), ..Default::default() };
        self.characters.insert(key.clone(), old);
        let mut profile = self.profiles.remove(&self.active).unwrap_or_default();
        profile.display = title.clone();
        profile.archived = true;
        profile.original = display.clone();
        self.profiles.insert(key, profile);
        self.characters.insert(self.active.clone(), fresh);
        self.profile().display = display;
        self.bases.remove(&self.active);
        Ok(title)
    }

    /// Traz uma jornada arquivada de volta com o nome que tinha; o que esse nome juntou depois é arquivado.
    /// Devolve o nome, que passa a ser o do personagem em jogo.
    pub fn unarchive(&mut self, title: &str, date: &str) -> Result<String, String> {
        let key = title.to_lowercase();
        let profile = self.profiles.get(&key).filter(|p| p.archived).ok_or("Essa jornada não está arquivada.")?;
        let name = profile.original.clone();
        if name.is_empty() {
            return Err("Não sei o nome que essa jornada tinha.".into());
        }
        let cursor = self.characters.get(&self.active).map(|s| s.cursor.clone()).unwrap_or_default();
        self.switch(&name);
        let used = |s: &Saved| !s.endgame.history.is_empty() || !s.bosses.history.is_empty() || !s.campaign.visited.is_empty();
        if self.characters.get(&self.active).is_some_and(used) || !self.profile().done.is_empty() {
            self.archive(date)?;
        }
        let mut saved = self.characters.remove(&key).unwrap_or_default();
        saved.cursor = cursor;
        saved.endgame.pid = 0;
        saved.bosses.pid = 0;
        let mut profile = self.profiles.remove(&key).unwrap_or_default();
        profile.archived = false;
        profile.display = name.clone();
        self.characters.insert(self.active.clone(), saved);
        self.profiles.insert(self.active.clone(), profile);
        self.bases.remove(&self.active);
        Ok(name)
    }

    /// Guarda o ponto de partida desta sessão do jogo, uma vez só.
    pub fn ensure_base(&mut self, session: &str, saved: Saved) {
        if self.bases.get(&self.active).is_none_or(|b| b.session != session) {
            self.bases.insert(self.active.clone(), Base { session: session.to_owned(), saved });
        }
    }

    /// Volta ao ponto de partida: reler o log depois disto conta a sessão de novo, uma vez só.
    /// `session` = primeira linha do que o log vai reler agora; se não for a da sessão guardada, nada muda.
    pub fn rewind(&mut self, session: &str) -> Result<(), String> {
        let base = self.bases.get(&self.active).ok_or("Ainda não há o ponto de partida desta sessão do jogo.")?;
        if base.session != session {
            return Err("O log não tem mais essa sessão inteira; nada foi mudado.".into());
        }
        self.characters.insert(self.active.clone(), base.saved.clone());
        Ok(())
    }

    /// Junta mapas e lutas de um arquivo aos do personagem atual, sem repetir. Nunca mexe no cursor.
    pub fn merge_history(&mut self, maps: Vec<eh2_endgame::MapSession>, bosses: Vec<eh2_bosses::BossSession>) -> usize {
        // o ponto de partida também recebe: senão reprocessar apagaria o que foi importado
        if let Some(base) = self.bases.get_mut(&self.active) {
            Self::merge_into(&mut base.saved, maps.clone(), bosses.clone());
        }
        Self::merge_into(self.characters.entry(self.active.clone()).or_default(), maps, bosses)
    }

    fn merge_into(saved: &mut Saved, maps: Vec<eh2_endgame::MapSession>, bosses: Vec<eh2_bosses::BossSession>) -> usize {
        let before = (saved.endgame.history.len(), saved.bosses.history.len());
        let mut added = 0;
        let h = &mut saved.endgame.history;
        for m in maps {
            if !h.iter().any(|x| x.seed == m.seed && x.area_id == m.area_id && x.started == m.started) {
                h.push(m);
                added += 1;
            }
        }
        h.sort_by_key(|m| m.started.seconds());
        h.drain(..h.len().saturating_sub(HISTORY_MAX.max(before.0)));
        let h = &mut saved.bosses.history;
        for b in bosses {
            if !h.iter().any(|x| x.boss == b.boss && x.started_at == b.started_at) {
                h.push(b);
                added += 1;
            }
        }
        h.sort_by_key(|b| b.started_at.seconds());
        h.drain(..h.len().saturating_sub(HISTORY_MAX.max(before.1)));
        added
    }

    pub fn profile_view(&mut self) -> serde_json::Value {
        let (names, archived) = (self.names(), self.listed(true));
        serde_json::json!({ "profile": self.profile(), "characters": names, "archived": archived, "waystones": self.waystones, "unknown_areas": self.unknown_areas })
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
        // passando do teto, saem as anotações de mapas que já não estão no histórico (nunca a nova)
        let alive: BTreeSet<String> = self
            .characters
            .get(&self.active)
            .map(|s| s.endgame.history.iter().chain(&s.endgame.current).map(|m| format!("{}:{}", m.area_id, m.seed)).collect())
            .unwrap_or_default();
        let notes = &mut self.profile().map_notes;
        if notes.len() >= MAP_NOTES_MAX {
            notes.retain(|k, _| alive.contains(k));
        }
        notes.insert(key, note);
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
    /// O que já estava contado ao abrir: só vale para a releitura.
    saved: Cursor,
    file: String,
    /// Linhas que terminam até aqui já estavam no arquivo quando o app abriu.
    replay_until: u64,
}

impl Trackers {
    pub fn new(data: &GameData, saved: Saved) -> Self {
        let mut t = Self {
            campaign: CampaignTracker::new(data.route.clone()),
            endgame: MapTracker::new(data.endgame.clone()),
            bosses: BossTracker::new(data.bosses.clone()),
            cursor: saved.cursor.clone(),
            saved: saved.cursor.clone(),
            file: String::new(),
            replay_until: u64::MAX,
        };
        t.campaign.restore(saved.campaign);
        t.endgame.restore(saved.endgame);
        t.bosses.restore(saved.bosses);
        t
    }

    /// Qual arquivo está sendo lido e o tamanho dele na abertura.
    pub fn follow(&mut self, file: String, replay_until: u64) {
        self.file = file;
        self.replay_until = replay_until;
    }

    fn counted(&self, record: &LogRecord, end: u64) -> bool {
        if end > self.replay_until {
            return false;
        }
        let c = &self.saved;
        if c.offset > 0 && !c.file.is_empty() && c.file == self.file && self.replay_until >= c.offset {
            return end <= c.offset;
        }
        // arquivo novo ou salvo antigo: pelo horário; outro processo é um jogo aberto depois, mesmo com o relógio mais cedo
        record.time.seconds() <= c.secs && (c.pid == 0 || record.pid == c.pid)
    }

    /// `end` = posição logo depois da linha no arquivo; `me` = nome do personagem nas configurações.
    pub fn apply(&mut self, record: &LogRecord, end: u64, me: &str) {
        if self.counted(record, end) {
            return;
        }
        let secs = record.time.seconds();
        let same_game = record.pid == self.cursor.pid;
        self.cursor = Cursor {
            file: self.file.clone(),
            offset: end,
            secs: if same_game { secs.max(self.cursor.secs) } else { secs },
            pid: record.pid,
        };
        if logic::is_other_player(&record.event, me) {
            return;
        }
        self.campaign.on_event(record);
        self.endgame.on_event(record);
        self.bosses.on_event(record);
    }

    pub fn save(&self) -> Saved {
        Saved { campaign: self.campaign.save(), endgame: self.endgame.save(), bosses: self.bosses.save(), cursor: self.cursor.clone() }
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
    crate::log_error(&format!("Arquivo ilegível guardado como {}; o app começou outro.", path.with_extension("corrompido").display()));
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

    /// Soma as de outra lista; devolve quantas eram novas. As marcações das repetidas se juntam.
    pub fn merge(&mut self, other: BuildList) -> usize {
        let (before, last) = (self.builds.len(), self.last);
        for b in other.builds {
            let id = self.add(b.name, b.xml);
            if let Some(mine) = self.builds.iter_mut().find(|x| x.id == id) {
                mine.done_gems.extend(b.done_gems);
            }
        }
        self.last = last;
        self.builds.len() - before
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

    /// As linhas com a posição em que cada uma termina, como o leitor do log entrega.
    fn positioned(text: &str) -> Vec<(u64, LogRecord)> {
        let mut end = 0;
        text.split_inclusive('\n')
            .filter_map(|line| {
                end += line.len() as u64;
                parse_line(line.trim_end()).map(|r| (end, r))
            })
            .collect()
    }

    fn run(t: &mut Trackers, lines: &[(u64, LogRecord)], me: &str) {
        lines.iter().for_each(|(end, r)| t.apply(r, *end, me));
    }

    /// Abre o app sobre o que foi salvo, com o arquivo `file` já no tamanho dos `lines`.
    fn reopen(data: &GameData, saved: Saved, file: &str, lines: &[(u64, LogRecord)]) -> Trackers {
        let mut t = Trackers::new(data, saved);
        t.follow(file.to_owned(), lines.last().map_or(0, |l| l.0));
        t
    }

    fn feed(t: &mut Trackers, me: &str) {
        run(t, &positioned(LOG), me);
    }

    fn area(pid: u32, time: &str, area: &str, seed: u32) -> String {
        format!("2026/05/19 {time} 1 2 [DEBUG Client {pid}] Generating level 79 area \"{area}\" with seed {seed}\n")
    }

    #[test]
    fn replay_through_the_three_trackers_and_twice_counts_once() {
        let data = data();
        let lines = positioned(LOG);
        let mut t = reopen(&data, Saved::default(), "a", &[]);
        run(&mut t, &lines, "Exile");
        let (c, e, b) = (t.campaign.state(), t.endgame.state(), t.bosses.state());
        assert_eq!(c.zone.as_ref().map(|z| z.area_id.as_str()), Some("G1_2"));
        assert_eq!(c.character_level, Some(3));
        assert_eq!(e.history.len(), 1);
        assert_eq!(e.history[0].deaths, 1);
        assert_eq!(b.history.len(), 1);
        // reabrir o app relê a mesma sessão por cima do que foi salvo, duas vezes
        for _ in 0..2 {
            let mut again = reopen(&data, t.save(), "a", &lines);
            run(&mut again, &lines, "Exile");
            assert_eq!((again.campaign.state(), again.endgame.state(), again.bosses.state()), (c.clone(), e.clone(), b.clone()));
            t = again;
        }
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
        let session =
            area(1, "23:00:00", "MapWoodland", 1) + &area(1, "22:10:00", "G_Endgame_Town", 1) + &area(1, "22:11:00", "MapMezzanine", 2);
        let mut t = reopen(&data, Saved::default(), "a", &[]);
        run(&mut t, &positioned(&session), "");
        assert_eq!(t.endgame.state().history.len(), 1);
        // reabre com o relógio ainda atrás e a linha nova das 22:12 conta, uma vez
        let mut again = reopen(&data, t.save(), "a", &positioned(&session));
        let longer = session + &area(1, "22:12:00", "MapWoodland", 3);
        run(&mut again, &positioned(&longer), "");
        assert_eq!(again.endgame.state().history.len(), 2);
        assert_eq!(again.endgame.state().current.map(|m| m.seed), Some(3));
    }

    #[test]
    fn truncated_file_and_another_file() {
        let data = data();
        let first = positioned(&(area(1, "10:00:00", "MapWoodland", 1) + &area(1, "10:05:00", "G_Endgame_Town", 1)));
        let mut t = reopen(&data, Saved::default(), "a", &[]);
        run(&mut t, &first, "");
        // apagado com o app aberto: tudo depois é novo, mesmo em posições já passadas
        t.follow("b".into(), 0);
        run(&mut t, &positioned(&area(2, "10:10:00", "MapMezzanine", 2)), "");
        assert_eq!(t.endgame.state().current.map(|m| m.seed), Some(2));
        // outro arquivo na abertura: o horário evita contar de novo o que já foi visto
        let mut other = reopen(&data, t.save(), "c", &first);
        run(&mut other, &positioned(&area(2, "10:00:00", "MapWoodland", 1)), "");
        assert_eq!(other.endgame.state().history.len(), 1);
    }

    #[test]
    fn rewind_recounts_the_session_once_and_archive_starts_clean() {
        let data = data();
        let lines = positioned(LOG);
        let mut store = Store::default();
        let mut t = reopen(&data, store.switch("Exile"), "a", &[]);
        store.ensure_base("s1", t.save());
        run(&mut t, &lines, "Exile");
        store.put(t.save());
        let counted = t.endgame.state();
        for _ in 0..2 {
            assert!(store.rewind("outra sessão").is_err());
            store.rewind("s1").unwrap();
            let mut again = reopen(&data, store.switch("Exile"), "a", &lines);
            // o mesmo marcador não sobrescreve o ponto de partida
            store.ensure_base("s1", again.save());
            run(&mut again, &lines, "Exile");
            store.put(again.save());
            assert_eq!(again.endgame.state(), counted);
        }
        let old = store.archive("2026-05-19").unwrap();
        assert_eq!(store.names(), ["Exile"]);
        assert_eq!(store.listed(true), std::slice::from_ref(&old));
        assert!(store.rewind("s1").is_err());
        let mut fresh = reopen(&data, store.switch("Exile"), "a", &lines);
        run(&mut fresh, &lines, "Exile");
        assert!(fresh.endgame.state().history.is_empty());
        // de volta com o nome de antes: conta de novo como o personagem em jogo
        store.switch("Exile");
        assert_eq!(store.unarchive(&old, "2026-05-20").unwrap(), "Exile");
        assert!(store.listed(true).is_empty());
        let mut back = reopen(&data, store.switch("Exile"), "a", &lines);
        assert_eq!(back.endgame.state().history.len(), 1);
        let longer =
            LOG.to_owned() + &area(1, "12:00:00", "MapWoodland", 77) + "2026/05/19 12:01:00 1 2 [INFO Client 1] : Exile has been slain.\n";
        run(&mut back, &positioned(&longer), "Exile");
        assert_eq!(back.endgame.state().current.map(|m| m.deaths), Some(1));
    }

    #[test]
    fn imported_history_is_merged_without_repeats() {
        let data = data();
        let mut store = Store::default();
        let mut t = Trackers::new(&data, store.switch("Exile"));
        feed(&mut t, "Exile");
        store.put(t.save());
        let saved = t.save();
        let (maps, bosses) = (saved.endgame.history, saved.bosses.history);
        assert_eq!(store.merge_history(maps.clone(), bosses.clone()), 0);
        store.switch("Outro");
        store.ensure_base("s1", Saved::default());
        assert_eq!(store.merge_history(maps, bosses), 2);
        // reprocessar depois de importar não apaga o importado
        store.rewind("s1").unwrap();
        assert_eq!(store.switch("Outro").endgame.history.len(), 1);
    }

    #[test]
    fn files_saved_by_older_versions_still_load() {
        let old = [
            include_str!("fixtures/history-0.4.0.json"),
            include_str!("fixtures/history-0.4.1.json"),
            include_str!("fixtures/history-0.5.0.json"),
        ];
        for text in old {
            let mut store: Store = serde_json::from_str(text).unwrap();
            let saved = store.switch("Exile");
            assert_eq!((saved.endgame.history.len(), saved.bosses.history.len()), (1, 1));
        }
        let builds: BuildList = serde_json::from_str(include_str!("fixtures/builds-0.4.1.json")).unwrap();
        assert_eq!(builds.builds.len(), 1);
        let builds: BuildList = serde_json::from_str(include_str!("fixtures/builds-0.5.0.json")).unwrap();
        assert!(builds.builds[0].done_gems.contains("0-0"));
        let now: Store = serde_json::from_str(include_str!("fixtures/history-0.5.0.json")).unwrap();
        assert!(now.profiles["exile"].map_notes.contains_key("MapWoodland:12"));
        // salvo antigo sobre o mesmo log: nada é contado de novo ao atualizar o app
        let data = data();
        let mut upgraded = reopen(&data, now.characters["exile"].clone(), "a", &positioned(LOG));
        let before = upgraded.endgame.state().history.len();
        run(&mut upgraded, &positioned(LOG), "Exile");
        assert_eq!(upgraded.endgame.state().history.len(), before);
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
    fn merged_builds_keep_marks_from_both() {
        let mut mine = BuildList::default();
        mine.add("a".into(), "<a/>".into());
        mine.builds[0].done_gems.insert("0-0".into());
        let mut other = mine.clone();
        other.builds[0].done_gems.insert("0-1".into());
        other.add("b".into(), "<b/>".into());
        assert_eq!(mine.merge(other), 1);
        assert_eq!(mine.builds[0].done_gems.len(), 2);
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
