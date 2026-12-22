//! Segue o log e alimenta os trackers.
use crate::*;
use eh2_core::{AreaKind, DEFAULT_TICK, LogTailer, SESSION_MARK, parse_line, paths, system_message};
use tauri_plugin_notification::NotificationExt;

/// Modelos de mensagem do sistema que o app não reconhece (só na memória, só na tela).
const UNKNOWN_MAX: usize = 100;

pub(crate) fn start_log(app: &AppHandle) {
    let st = app.state::<AppState>();
    let user = lock(&st.settings).log_path.trim().to_owned();
    let path = paths::find_client_log((!user.is_empty()).then_some(Path::new(&user)));
    let stop = Arc::new(AtomicBool::new(false));
    // segurando `states`: a thread do log antigo confere o stop sob o mesmo lock, então não publica mais nada
    let mut states = lock(&st.states);
    std::mem::replace(&mut *lock(&st.log_stop), stop.clone()).store(true, Ordering::Relaxed);
    *lock(&st.log_path) = path.clone();
    lock(&st.recent).clear();
    {
        // trocar de personagem relê a sessão: o que já foi anotado continua, sem contar de novo
        let mut diagnosed = lock(&st.diagnosed);
        if diagnosed.0 != path {
            *diagnosed = (path.clone(), 0);
            lock(&st.unknown).clear();
        }
    }
    *lock(&st.seen) = (0, None);
    states.clear();

    let character = lock(&st.settings).character.clone();
    let mut trackers = {
        let mut history = lock(&st.history);
        Trackers::new(&st.data, history.switch(&character))
    };
    keep(&st, &trackers);
    publish(app, &mut states, &trackers);
    emit_profile(app);
    let _ = app.emit("log://status", path.as_ref().map(|p| p.display().to_string()));
    drop(states);
    let Some(path) = path else { return };

    let app = app.clone();
    thread::spawn(move || {
        let mut tailer = LogTailer::open_session(path);
        trackers.follow(tailer.file_id(), tailer.opened_len());
        // o primeiro lote é a releitura da sessão: não avisa zona nova por ele
        let mut replay = true;
        // nomes vistos em level up: para sugerir o personagem, nunca para trocar sozinho
        let mut names: std::collections::BTreeMap<String, u32> = Default::default();
        let mut pending_area: Option<String> = None;
        while !stop.load(Ordering::Relaxed) {
            // erro de leitura (arquivo ocupado, jogo ainda não instalado) é tentado de novo no próximo giro
            let lines = tailer.poll_positioned().unwrap_or_default();
            if tailer.take_restarted() {
                trackers.follow(tailer.file_id(), 0);
                lock(&app.state::<AppState>().diagnosed).1 = 0;
            }
            if !lines.is_empty() {
                let st = app.state::<AppState>();
                let mut states = lock(&st.states);
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let visited_before = visited(&states);
                let mut parsed = false;
                for (end, line) in &lines {
                    if line.contains(SESSION_MARK) {
                        lock(&st.history).ensure_base(line, trackers.save());
                    }
                    let Some(rec) = parse_line(line) else {
                        let mut diagnosed = lock(&st.diagnosed);
                        if *end > diagnosed.1
                            && let Some(body) = system_message(line)
                        {
                            diagnosed.1 = *end;
                            note_unknown(&mut lock(&st.unknown), body);
                        }
                        continue;
                    };
                    note_area(&app, &st, &rec.event, &mut pending_area);
                    if let GameEvent::LevelUp { character, .. } = &rec.event {
                        *names.entry(character.clone()).or_default() += 1;
                    }
                    if !matches!(rec.event, GameEvent::Whisper { .. }) {
                        let mut seen = lock(&st.seen);
                        seen.0 += 1;
                        seen.1 = Some(rec.clone());
                        let mut recent = lock(&st.recent);
                        if recent.len() == RECENT_EVENTS {
                            recent.pop_front();
                        }
                        recent.push_back(rec.clone());
                    }
                    trackers.apply(&rec, *end, &character);
                    parsed = true;
                }
                // só linhas que o app entende mudam o que há para gravar
                if parsed {
                    keep(&st, &trackers);
                    publish(&app, &mut states, &trackers);
                    let hint = json!(suggest(&names, &character));
                    if states.get("hint") != Some(&hint) {
                        let _ = app.emit("hint://state", &hint);
                        states.insert("hint".into(), hint);
                    }
                }
                // só a primeira visita avisa
                if !replay
                    && visited(&states) > visited_before
                    && lock(&st.settings).notify
                    && let Some(zone) = zone_name(&states)
                {
                    let _ = app.notification().builder().title("Exile Hub 2").body(zone).show();
                }
                replay = false;
            }
            thread::sleep(DEFAULT_TICK);
        }
    });
}

fn zone_name(states: &serde_json::Map<String, Value>) -> Option<String> {
    let c = states.get("campaign")?;
    Some(format!("Ato {} — {}", c["act"], c["zone"]["name"].as_str()?))
}

fn visited(states: &serde_json::Map<String, Value>) -> u64 {
    let acts = states.get("campaign").and_then(|c| c["acts"].as_array());
    acts.map_or(0, |a| a.iter().filter_map(|x| x["visited"].as_u64()).sum())
}

/// O nome que mais subiu de nível (2 vezes ou mais), se o configurado não apareceu nenhuma.
pub(crate) fn suggest(names: &std::collections::BTreeMap<String, u32>, me: &str) -> Option<String> {
    if names.keys().any(|n| n.to_lowercase() == me.trim().to_lowercase()) {
        return None;
    }
    names.iter().filter(|(_, n)| **n >= 2).max_by_key(|(_, n)| **n).map(|(name, _)| name.clone())
}

/// Guarda o modelo (números viram N) e quantas vezes apareceu.
fn note_unknown(list: &mut Vec<(String, u32)>, body: &str) {
    let mut key = String::new();
    for c in body.chars().take(200) {
        match c.is_ascii_digit() {
            true if key.ends_with('N') => {}
            true => key.push('N'),
            false => key.push(c),
        }
    }
    match list.iter_mut().find(|(k, _)| *k == key) {
        Some(e) => e.1 += 1,
        None => {
            if list.len() == UNKNOWN_MAX {
                list.remove(0);
            }
            list.push((key, 1));
        }
    }
}

/// Área fora dos três arquivos de dados: id e nome de cena são o que falta para completá-los.
fn note_area(app: &AppHandle, st: &AppState, event: &GameEvent, pending: &mut Option<String>) {
    match event {
        GameEvent::AreaGenerated { area_id, area_kind, .. } => {
            let town = matches!(area_kind, AreaKind::Town | AreaKind::Hideout);
            *pending = (!town && !st.data.knows(area_id)).then(|| area_id.clone());
        }
        GameEvent::AreaEntered { name } => {
            if let Some(id) = pending.take() {
                let added = lock(&st.history).add_unknown_area(id, name.clone());
                if added {
                    emit_profile(app);
                }
            }
        }
        _ => {}
    }
}

/// Manda para a tela o que mudou e atualiza o texto do ícone na bandeja.
pub(crate) fn publish(app: &AppHandle, states: &mut serde_json::Map<String, Value>, t: &Trackers) {
    let mut changed = false;
    for (id, state) in [("campaign", json!(t.campaign.state())), ("endgame", json!(t.endgame.state())), ("bosses", json!(t.bosses.state()))]
    {
        if states.get(id) != Some(&state) {
            let _ = app.emit(&format!("{id}://state"), &state);
            states.insert(id.into(), state);
            changed = true;
        }
    }
    if changed {
        set_tooltip(app, &tooltip(states));
    }
}

/// "No mapa: X (desde 22:10)" não envelhece como um cronômetro envelheceria.
fn tooltip(states: &serde_json::Map<String, Value>) -> String {
    let map = states.get("endgame").filter(|e| e["in_map"] == true).map(|e| &e["current"]);
    if let Some(m) = map {
        let name = m["name"].as_str().or(m["area_id"].as_str()).unwrap_or("?");
        return format!("No mapa: {name} (desde {:02}:{:02})", m["started"]["hour"], m["started"]["minute"]);
    }
    zone_name(states).unwrap_or_else(|| "Exile Hub 2".into())
}

/// Muda o que é dos trackers (restaurar, arquivar, juntar, reprocessar): para o log, muda uma cópia, grava, e
/// religa o log em qualquer caso.
pub(crate) fn change_store<T>(app: &AppHandle, change: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    change_store_then(app, change, |_, _| Ok(()))
}

/// `after` só roda com o histórico já gravado, e antes de o log religar (o que ele mudar vale na religada).
pub(crate) fn change_store_then<T>(
    app: &AppHandle,
    change: impl FnOnce(&mut Store) -> Result<T, String>,
    after: impl FnOnce(&AppState, &T) -> Result<(), String>,
) -> Result<T, String> {
    let st = app.state::<AppState>();
    let done = {
        // com `states` preso, a thread do log vê o stop antes de gravar qualquer coisa
        let _states = lock(&st.states);
        lock(&st.log_stop).store(true, Ordering::Relaxed);
        let mut history = lock(&st.history);
        let mut next = history.clone();
        change(&mut next).and_then(|value| {
            save_history(&st, &next)?;
            *history = next;
            Ok(value)
        })
    };
    let done = done.and_then(|value| after(&st, &value).map(|()| value));
    start_log(app);
    done
}

/// Grava o progresso do personagem atual.
pub(crate) fn keep(st: &AppState, t: &Trackers) {
    let mut history = lock(&st.history);
    history.put(t.save());
    // a falha já vai para o log de erros
    let _ = save_history(st, &history);
}

pub(crate) fn save_history(st: &AppState, history: &Store) -> Result<(), String> {
    if !st.history_writable {
        return Err("Não deu para ler o histórico salvo; nada é gravado por cima dele.".into());
    }
    store::write_json(&st.dir.join("history.json"), history).inspect_err(|e| log_error(&format!("histórico: {e}")))
}

/// Checklist, build e anotações do personagem atual.
pub(crate) fn emit_profile(app: &AppHandle) {
    let st = app.state::<AppState>();
    let view = lock(&st.history).profile_view();
    let _ = app.emit("profile://state", view);
}

#[cfg(test)]
mod tests {
    #[test]
    fn suggests_only_a_name_that_repeats_and_never_over_the_configured_one() {
        let names: std::collections::BTreeMap<String, u32> = [("Exile".to_owned(), 3), ("Outro".to_owned(), 1)].into();
        assert_eq!(super::suggest(&names, "").as_deref(), Some("Exile"));
        assert_eq!(super::suggest(&names, "Terceiro").as_deref(), Some("Exile"));
        assert_eq!(super::suggest(&names, "outro"), None);
        assert_eq!(super::suggest(&Default::default(), ""), None);
    }
}
