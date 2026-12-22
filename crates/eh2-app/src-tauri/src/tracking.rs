//! Segue o log e alimenta os trackers.
use crate::*;
use eh2_core::{DEFAULT_TICK, EventBus, LogTailer, paths};

// ---------- log ----------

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
    *lock(&st.seen) = (0, None);
    states.clear();

    let character = lock(&st.settings).character.clone();
    let mut trackers = {
        let mut history = lock(&st.history);
        Trackers::new(&st.data, history.switch(&character))
    };
    keep(&st, &trackers);
    publish(app, &mut states, &trackers);
    let _ = app.emit("log://status", path.as_ref().map(|p| p.display().to_string()));
    drop(states);
    let Some(path) = path else { return };

    let bus = EventBus::new();
    let rx = bus.subscribe();
    let pump_stop = stop.clone();
    thread::spawn(move || bus.pump(LogTailer::open_session(path), DEFAULT_TICK, &pump_stop));
    let app = app.clone();
    thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let st = app.state::<AppState>();
            let mut states = lock(&st.states);
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // tudo o que já está na fila (a releitura da sessão ao abrir) vira um só estado para a tela
            for rec in std::iter::once(first).chain(rx.try_iter()) {
                if !matches!(rec.event, GameEvent::Whisper { .. }) {
                    let mut seen = lock(&st.seen);
                    seen.0 += 1;
                    seen.1 = Some((*rec).clone());
                    let mut recent = lock(&st.recent);
                    if recent.len() == RECENT_EVENTS {
                        recent.pop_front();
                    }
                    recent.push_back((*rec).clone());
                }
                trackers.apply(&rec, &character);
            }
            keep(&st, &trackers);
            publish(&app, &mut states, &trackers);
        }
    });
}

/// Manda para a tela o que mudou.
pub(crate) fn publish(app: &AppHandle, states: &mut serde_json::Map<String, Value>, t: &Trackers) {
    for (id, state) in [("campaign", json!(t.campaign.state())), ("endgame", json!(t.endgame.state())), ("bosses", json!(t.bosses.state()))]
    {
        if states.get(id) != Some(&state) {
            let _ = app.emit(&format!("{id}://state"), &state);
            states.insert(id.into(), state);
        }
    }
}

/// Grava o progresso do personagem atual.
pub(crate) fn keep(st: &AppState, t: &Trackers) {
    let mut history = lock(&st.history);
    history.put(t.save());
    if st.history_writable
        && let Err(e) = store::write_json(&st.dir.join("history.json"), &*history)
    {
        eprintln!("histórico: {e}");
    }
}
