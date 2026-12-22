// sem console também no debug: o abrir.bat abre só a janela
#![windows_subsystem = "windows"]
//! Liga os crates na janela: log -> trackers -> eventos Tauri, builds,
//! configurações e relatório de bug. Nenhuma regra de jogo aqui; o app nunca simula tecla nem clique.
mod logic;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use eh2_bosses::BossTracker;
use eh2_campaign::CampaignTracker;
use eh2_core::{DEFAULT_TICK, EventBus, GameEvent, LogRecord, LogTailer, Module, paths};
use logic::{GameData, RECENT_EVENTS, Settings};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_updater::UpdaterExt;

const MAX_REDIRECTS: usize = 3;
const DATA_CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Checagem automática de dados novos: no máximo uma vez por dia (hora guardada no mtime deste arquivo).
const DATA_CHECK_FILE: &str = "data-check.txt";

struct AppState {
    dir: PathBuf,
    data: GameData,
    settings: Mutex<Settings>,
    /// Último `state()` de cada tracker ("campaign", "endgame", "bosses"), para a janela que abre depois.
    states: Mutex<serde_json::Map<String, Value>>,
    recent: Mutex<VecDeque<LogRecord>>,
    log_path: Mutex<Option<PathBuf>>,
    log_stop: Mutex<Arc<AtomicBool>>,
    /// Versão nova achada ao abrir ({version, notes}), para a janela que carregar depois do evento.
    update: Mutex<Option<Value>>,
}

/// Mutex envenenado (um thread caiu) não derruba o app: o dado continua utilizável.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------- log ----------

fn start_log(app: &AppHandle) {
    let st = app.state::<AppState>();
    let user = lock(&st.settings).log_path.trim().to_owned();
    let path = paths::find_client_log((!user.is_empty()).then_some(Path::new(&user)));
    let stop = Arc::new(AtomicBool::new(false));
    // segurando `states`: a thread do log antigo confere o stop sob o mesmo lock, então não publica mais nada
    let mut states = lock(&st.states);
    std::mem::replace(&mut *lock(&st.log_stop), stop.clone()).store(true, Ordering::Relaxed);
    *lock(&st.log_path) = path.clone();
    lock(&st.recent).clear();
    states.clear();

    let mut campaign = CampaignTracker::new(st.data.route.clone());
    let mut endgame = eh2_endgame::MapTracker::new(st.data.endgame.clone());
    let mut bosses = BossTracker::new(st.data.bosses.clone());
    let publish = move |app: &AppHandle,
                        states: &mut serde_json::Map<String, Value>,
                        c: &CampaignTracker,
                        e: &eh2_endgame::MapTracker,
                        b: &BossTracker| {
        for (id, state) in [("campaign", json!(c.state())), ("endgame", json!(e.state())), ("bosses", json!(b.state()))] {
            if states.get(id) != Some(&state) {
                let _ = app.emit(&format!("{id}://state"), &state);
                states.insert(id.into(), state);
            }
        }
    };
    publish(app, &mut states, &campaign, &endgame, &bosses);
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
            // tudo o que já está na fila (o replay da sessão ao abrir) vira um só estado para a tela
            for rec in std::iter::once(first).chain(rx.try_iter()) {
                if !matches!(rec.event, GameEvent::Whisper { .. }) {
                    let mut recent = lock(&st.recent);
                    if recent.len() == RECENT_EVENTS {
                        recent.pop_front();
                    }
                    recent.push_back((*rec).clone());
                }
                if logic::is_other_player(&rec.event, &lock(&st.settings).character) {
                    continue;
                }
                campaign.on_event(&rec);
                endgame.on_event(&rec);
                bosses.on_event(&rec);
            }
            publish(&app, &mut states, &campaign, &endgame, &bosses);
        }
    });
}

// ---------- rede (links de build e dados) ----------

/// Download (link de build ou dados): segue até 3 redirecionamentos, só para o mesmo host.
fn download(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).redirects(0).user_agent(&logic::user_agent()).build();
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let resp = match agent.get(&url).call() {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(e.to_string()),
        };
        let status = resp.status();
        if !(300..=399).contains(&status) {
            let body = resp.into_string().map_err(|e| e.to_string())?;
            return ok_body(&url, status, body);
        }
        let location = resp.header("Location").unwrap_or_default().to_owned();
        url = logic::same_host_redirect(&url, &location)?;
    }
    Err(format!("Redirecionamentos demais (mais de {MAX_REDIRECTS}) ao baixar {url}."))
}

fn ok_body(url: &str, status: u16, body: String) -> Result<String, String> {
    match status {
        200..=299 => Ok(body),
        s => Err(format!("{url} respondeu HTTP {s}.")),
    }
}

// ---------- atualização (app e dados) ----------

/// Uma checagem ao abrir; erro de rede só vai para o log.
async fn check_app_update(app: AppHandle) {
    let found = match app.updater() {
        Ok(u) => u.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match found {
        Ok(Some(u)) => {
            let info = json!({ "version": u.version, "notes": u.body });
            *lock(&app.state::<AppState>().update) = Some(info.clone());
            let _ = app.emit("update://available", info);
        }
        Ok(None) => {}
        Err(e) => eprintln!("updater: {e}"),
    }
}

/// Baixa `data/*.json` do repositório e grava em `<app_data>/data` só o que parsear e tiver `revision` maior.
/// Escreve num `.tmp` e renomeia: nunca fica arquivo quebrado. Vale na próxima abertura.
fn update_data_files(app: &AppHandle) -> Result<Vec<String>, String> {
    let st = app.state::<AppState>();
    let dir = st.dir.join("data");
    // versões que a próxima abertura carregaria (inclui o que já foi gravado nesta sessão)
    let current = logic::load_all(&dir)?.versions;
    let mut changed = Vec::new();
    let mut errors = Vec::new();
    for (name, _, _) in &current {
        let text = match download(&format!("{}{name}", logic::DATA_URL)) {
            Ok(t) => t,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if logic::data_to_write(name, &text, logic::current_revision(&dir, name)).is_none() {
            continue;
        }
        let tmp = dir.join(format!("{name}.tmp"));
        match std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, dir.join(name))) {
            Ok(()) => changed.push(name.clone()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                errors.push(format!("Não deu para gravar {name}: {e}"));
            }
        }
    }
    if !changed.is_empty() {
        let _ = app.emit("data://updated", &changed);
    }
    if !errors.is_empty() && changed.is_empty() {
        return Err(errors.join(" "));
    }
    // marca a checagem do dia só quando deu certo: abrir sem internet não trava por 24 h
    if errors.is_empty() {
        let _ = std::fs::write(st.dir.join(DATA_CHECK_FILE), "");
    }
    Ok(changed)
}

// ---------- comandos ----------

#[tauri::command]
fn snapshot(st: State<'_, AppState>) -> Value {
    json!({
        "app_version": logic::APP_VERSION,
        "settings": *lock(&st.settings),
        "log_path": lock(&st.log_path).as_ref().map(|p| p.display().to_string()),
        "states": *lock(&st.states),
        "update": lock(&st.update).clone(),
        "data": st.data.versions.iter().map(|(n, v, o)| json!({ "name": n, "game_version": v, "local": o })).collect::<Vec<_>>(),
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, st: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let old = lock(&st.settings).clone();
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(st.dir.join("settings.json"), text).map_err(|e| format!("Não deu para salvar as configurações: {e}"))?;
    let restart = settings.log_path != old.log_path || settings.character != old.character;
    *lock(&st.settings) = settings;
    // reiniciar zera os trackers: só se o log ou o personagem mudou, ou o log ainda não foi achado
    if restart || lock(&st.log_path).is_none() {
        start_log(&app);
    }
    Ok(())
}

/// Código do PoB, XML ou link de um site conhecido (o app baixa só esses).
#[tauri::command]
async fn import_build(text: String) -> Result<eh2_builds::Build, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let text = text.trim();
        let code = match eh2_builds::raw_code_url(text) {
            Some(url) => download(&url)?,
            None if text.starts_with("http") => return Err("Link de um site que o app não conhece. Cole o código do PoB.".into()),
            None => text.to_owned(),
        };
        let code = code.trim();
        let xml = if code.starts_with('<') { code.to_owned() } else { eh2_builds::decode_code(code).map_err(|e| e.to_string())? };
        eh2_builds::Build::from_xml(&xml).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Área de transferência, só quando o usuário clica em "Colar e ler".
#[tauri::command]
fn clipboard_text(app: AppHandle) -> Result<String, String> {
    app.clipboard().read_text().map_err(|e| format!("Não deu para ler a área de transferência: {e}"))
}

/// Texto de um waystone copiado no jogo (Ctrl+C). O app só lê o que o usuário colou.
#[tauri::command]
fn read_waystone(text: String) -> Result<eh2_endgame::Waystone, String> {
    eh2_core::parse_item_text(&text)
        .and_then(|item| eh2_endgame::parse_waystone(&item))
        .ok_or_else(|| "Não reconheci um waystone. Por enquanto só leio o texto copiado com o jogo em inglês.".into())
}

/// Baixa e instala a versão nova (assinatura conferida pelo plugin) e reinicia o app.
#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| format!("Não deu para buscar a atualização: {e}"))?;
    let update = update.ok_or("Nenhuma versão nova.")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| format!("Não deu para instalar a atualização: {e}"))?;
    app.restart()
}

/// Botão "Buscar dados novos": devolve os arquivos trocados (valem na próxima abertura).
#[tauri::command]
async fn update_data(app: AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || update_data_files(&app)).await.map_err(|e| e.to_string())?
}

/// Copia o relatório para o clipboard e salva em `<app_data>/relatorio-bug.txt`. Nada vai pela rede.
#[tauri::command]
fn bug_report(app: AppHandle, st: State<'_, AppState>) -> Result<String, String> {
    let text = logic::bug_report(&st.data.versions, lock(&st.recent).iter());
    let file = st.dir.join("relatorio-bug.txt");
    std::fs::write(&file, &text).map_err(|e| format!("Não deu para salvar o relatório: {e}"))?;
    app.clipboard().write_text(text).map_err(|e| format!("Relatório salvo, mas não deu para copiar: {e}"))?;
    Ok(file.display().to_string())
}

/// Sem console, erro de abertura e panic vão para `%TEMP%\exile-hub-2-erro.log` (o abrir.bat mostra esse arquivo).
fn error_log(msg: &str) {
    let _ = std::fs::write(std::env::temp_dir().join("exile-hub-2-erro.log"), msg);
}

fn main() {
    std::panic::set_hook(Box::new(|info| error_log(&format!("Exile Hub 2 travou: {info}"))));
    let result = tauri::Builder::default()
        // primeiro plugin: a segunda abertura só traz a janela que já existe e sai (um LogTailer)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(dir.join("data"))?;
            let data = logic::load_all(&dir.join("data"))?;
            let settings = Settings::load(&dir.join("settings.json"));
            app.manage(AppState {
                dir,
                data,
                settings: Mutex::new(settings),
                states: Mutex::default(),
                recent: Mutex::default(),
                log_path: Mutex::default(),
                log_stop: Mutex::default(),
                update: Mutex::default(),
            });
            // aberto por outro programa (atalho, abrir.bat) a janela nasce atrás das outras
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_focus();
            }
            start_log(app.handle());
            tauri::async_runtime::spawn(check_app_update(app.handle().clone()));
            let st = app.state::<AppState>();
            let checked = std::fs::metadata(st.dir.join(DATA_CHECK_FILE)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if checked.is_none_or(|age| age >= DATA_CHECK_EVERY) {
                let app = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = update_data_files(&app) {
                        eprintln!("dados: {e}");
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            save_settings,
            import_build,
            install_update,
            update_data,
            bug_report,
            read_waystone,
            clipboard_text
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        error_log(&format!("Exile Hub 2 não abriu: {e}"));
        std::process::exit(1);
    }
}
