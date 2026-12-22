// sem console também no debug: o abrir.bat abre só a janela
#![windows_subsystem = "windows"]
//! Liga os crates na janela: log -> trackers -> eventos Tauri, price check pelo atalho, builds,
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
    time::{Duration, Instant, SystemTime},
};

use eh2_bosses::BossTracker;
use eh2_campaign::CampaignTracker;
use eh2_core::{DEFAULT_TICK, EventBus, GameEvent, LogRecord, LogTailer, Module, RateGate, parse_item_text, paths};
use eh2_price_check::{StatIndex, TradeClient, Transport, UreqTransport};
use logic::{GameData, RECENT_EVENTS, Settings, user_agent};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_updater::UpdaterExt;

const SITE: &str = "https://www.pathofexile.com";
/// Bloqueio depois de um 429 sem cabeçalhos de limite (mesmo valor do eh2-price-check).
const BLIND_429_WAIT: u64 = 10;
const MAX_REDIRECTS: usize = 3;
const STATS_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// Checagem automática de dados novos: no máximo uma vez por dia (hora guardada no mtime deste arquivo).
const DATA_CHECK_FILE: &str = "data-check.txt";

struct Trade {
    user_agent: String,
    client: TradeClient<UreqTransport>,
    stats_at: Option<SystemTime>,
}

struct AppState {
    dir: PathBuf,
    data: GameData,
    settings: Mutex<Settings>,
    /// Último `state()` de cada tracker ("campaign", "endgame", "bosses"), para a janela que abre depois.
    states: Mutex<serde_json::Map<String, Value>>,
    recent: Mutex<VecDeque<LogRecord>>,
    log_path: Mutex<Option<PathBuf>>,
    log_stop: Mutex<Arc<AtomicBool>>,
    trade: Mutex<Option<Trade>>,
    /// Ligas e stats da trade: outra política de limite que search/fetch.
    data_gate: Mutex<RateGate>,
    leagues: Mutex<Option<Vec<String>>>,
    /// Erro ao registrar o atalho (mostrado na aba Configurações).
    shortcut_error: Mutex<Option<String>>,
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
    let publish = move |app: &AppHandle, states: &mut serde_json::Map<String, Value>, c: &CampaignTracker, e: &eh2_endgame::MapTracker, b: &BossTracker| {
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
    thread::spawn(move || bus.pump(LogTailer::open_at_end(path), DEFAULT_TICK, &pump_stop));
    let app = app.clone();
    thread::spawn(move || {
        for rec in rx {
            let st = app.state::<AppState>();
            let mut states = lock(&st.states);
            if stop.load(Ordering::Relaxed) {
                break;
            }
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
            publish(&app, &mut states, &campaign, &endgame, &bosses);
        }
    });
}

// ---------- rede (ligas, stats, links de build) ----------

/// Download fora da GGG (link de build): segue até 3 redirecionamentos, só para o mesmo host.
fn download(url: &str) -> Result<String, String> {
    let ua = logic::download_user_agent();
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let resp = UreqTransport::default().request(&url, &ua, None).map_err(|e| e.to_string())?;
        if !(300..=399).contains(&resp.status) {
            return ok_body(&url, resp.status, resp.body);
        }
        let location = resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Location")).map(|(_, v)| v.as_str()).unwrap_or_default();
        url = logic::same_host_redirect(&url, location)?;
    }
    Err(format!("Redirecionamentos demais (mais de {MAX_REDIRECTS}) ao baixar {url}."))
}

fn ok_body(url: &str, status: u16, body: String) -> Result<String, String> {
    match status {
        200..=299 => Ok(body),
        s => Err(format!("{url} respondeu HTTP {s}.")),
    }
}

/// API da GGG: passa pelo gate e não segue redirecionamento nenhum (um 3xx vira erro).
fn ggg_get(url: &str, ua: &str, gate: &Mutex<RateGate>) -> Result<String, String> {
    let mut g = lock(gate);
    let wait = g.wait(Instant::now());
    if !wait.is_zero() {
        return Err(format!("Limite da API da GGG: espere {} s.", wait.as_secs().max(1)));
    }
    g.record_request(Instant::now());
    let resp = UreqTransport::default().request(url, ua, None).map_err(|e| e.to_string())?;
    let now = Instant::now();
    g.update(|n| resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone()), now);
    if resp.status == 429 {
        // 429 sem cabeçalhos de limite: bloqueia o gate nós mesmos, como o `send` do eh2-price-check
        if g.wait(now).is_zero() {
            g.update(|n| (n == "Retry-After").then(|| BLIND_429_WAIT.to_string()), now);
        }
        return Err(format!("Limite da API da GGG: espere {} s.", g.wait(now).as_secs().max(1)));
    }
    ok_body(url, resp.status, resp.body)
}

fn need_contact(s: &Settings) -> Result<String, String> {
    if s.contact.trim().is_empty() {
        return Err("Falta seu contato nas Configurações (e-mail ou conta da GGG). A API de trade exige.".into());
    }
    Ok(user_agent(&s.contact))
}

/// `/api/trade2/data/stats` no máximo uma vez por dia, guardado em `<app_data>/trade-stats.json`.
fn load_stats(st: &AppState, ua: &str) -> Result<StatIndex, String> {
    let file = st.dir.join("trade-stats.json");
    let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < STATS_MAX_AGE);
    let cached = || std::fs::read_to_string(&file).ok().and_then(|t| StatIndex::from_json(&t).ok());
    if fresh && let Some(idx) = cached() {
        return Ok(idx);
    }
    match ggg_get(&format!("{SITE}/api/trade2/data/stats"), ua, &st.data_gate) {
        Ok(text) => {
            let idx = StatIndex::from_json(&text).map_err(|e| e.to_string())?;
            let _ = std::fs::write(&file, text);
            Ok(idx)
        }
        Err(e) => cached().ok_or(e),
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

// ---------- price check ----------

fn price_check(app: &AppHandle) -> Result<Value, String> {
    let st = app.state::<AppState>();
    let s = lock(&st.settings).clone();
    let text = app.clipboard().read_text().unwrap_or_default();
    let item = parse_item_text(&text).ok_or("A área de transferência não tem um item do PoE 2. Copie o item no jogo com Ctrl+C e aperte o atalho.")?;
    let label = item.name.clone().map_or(item.base.clone(), |n| format!("{n} — {}", item.base));
    let ua = need_contact(&s)?;
    if s.league.trim().is_empty() {
        return Err("Escolha a liga nas Configurações.".into());
    }
    let mut trade = lock(&st.trade);
    let t = trade.get_or_insert_with(|| Trade { user_agent: ua.clone(), client: TradeClient::new(UreqTransport::default(), ua.clone()), stats_at: None });
    // contato novo: mesmo cliente, gates e cache mantidos
    if t.user_agent != ua {
        t.client.set_user_agent(ua.clone());
        t.user_agent = ua.clone();
    }
    if t.stats_at.and_then(|at| at.elapsed().ok()).is_none_or(|age| age >= STATS_MAX_AGE) {
        t.client.set_stats(load_stats(&st, &ua)?);
        t.stats_at = Some(SystemTime::now());
    }
    let result = t.client.price(&s.league, &item).map_err(|e| e.to_string())?;
    Ok(json!({ "item": label, "result": result }))
}

/// Uma tecla do usuário = uma ação: lê o clipboard uma vez e mostra o resultado.
fn run_price_check(app: AppHandle) {
    tauri::async_runtime::spawn_blocking(move || {
        let _ = app.emit("price://busy", ());
        let out = price_check(&app).unwrap_or_else(|e| json!({ "error": e }));
        let _ = app.emit("price://result", out);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
        }
    });
}

fn register_shortcut(app: &AppHandle, keys: &str) -> Result<(), String> {
    let shortcut: Shortcut = keys.parse().map_err(|_| format!("Atalho inválido: {keys}"))?;
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    gs.register(shortcut).map_err(|e| format!("Não deu para registrar o atalho {keys}: {e}"))
}

// ---------- comandos ----------

#[tauri::command]
fn snapshot(st: State<'_, AppState>) -> Value {
    json!({
        "app_version": logic::APP_VERSION,
        "settings": *lock(&st.settings),
        "log_path": lock(&st.log_path).as_ref().map(|p| p.display().to_string()),
        "states": *lock(&st.states),
        "shortcut_error": lock(&st.shortcut_error).clone(),
        "update": lock(&st.update).clone(),
        "data": st.data.versions.iter().map(|(n, v, o)| json!({ "name": n, "game_version": v, "local": o })).collect::<Vec<_>>(),
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, st: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let old = lock(&st.settings).clone();
    if settings.shortcut != old.shortcut || lock(&st.shortcut_error).is_some() {
        if let Err(e) = register_shortcut(&app, &settings.shortcut) {
            let _ = register_shortcut(&app, &old.shortcut);
            return Err(e);
        }
        *lock(&st.shortcut_error) = None;
    }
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

#[tauri::command]
fn check_price(app: AppHandle) {
    run_price_check(app);
}

/// Lista de `/api/trade2/data/leagues`, buscada uma vez por sessão.
#[tauri::command]
async fn leagues(app: AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        if let Some(l) = lock(&st.leagues).clone() {
            return Ok(l);
        }
        let ua = need_contact(&lock(&st.settings))?;
        let text = ggg_get(&format!("{SITE}/api/trade2/data/leagues"), &ua, &st.data_gate)?;
        // UNVERIFIED: formato {"result":[{"id","realm","text"}]} visto no Exiled-Exchange-2; conferir na aba de rede do site.
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("Resposta inesperada das ligas: {e}"))?;
        let list: Vec<String> = v["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["realm"].as_str().is_none_or(|r| r == "poe2"))
            .filter_map(|l| l["id"].as_str().map(str::to_owned))
            .collect();
        *lock(&st.leagues) = Some(list.clone());
        Ok(list)
    })
    .await
    .map_err(|e| e.to_string())?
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
        // primeiro plugin: a segunda abertura só traz a janela que já existe e sai (um atalho, um LogTailer)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        run_price_check(app.clone());
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(dir.join("data"))?;
            let data = logic::load_all(&dir.join("data"))?;
            let settings = Settings::load(&dir.join("settings.json"));
            let shortcut = settings.shortcut.clone();
            app.manage(AppState {
                dir,
                data,
                settings: Mutex::new(settings),
                states: Mutex::default(),
                recent: Mutex::default(),
                log_path: Mutex::default(),
                log_stop: Mutex::default(),
                trade: Mutex::default(),
                data_gate: Mutex::new(RateGate::new()),
                leagues: Mutex::default(),
                shortcut_error: Mutex::new(register_shortcut(app.handle(), &shortcut).err()),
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
            if checked.is_none_or(|age| age >= STATS_MAX_AGE) {
                let app = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = update_data_files(&app) {
                        eprintln!("dados: {e}");
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![snapshot, save_settings, check_price, leagues, import_build, install_update, update_data, bug_report])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        error_log(&format!("Exile Hub 2 não abriu: {e}"));
        std::process::exit(1);
    }
}
