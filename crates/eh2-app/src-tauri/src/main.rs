// sem console também no debug: o abrir.bat abre só a janela
#![windows_subsystem = "windows"]
//! Liga os crates na janela: log -> trackers -> eventos Tauri, builds,
//! configurações e relatório de bug. Nenhuma regra de jogo aqui; o app nunca simula tecla nem clique.
mod backup;
mod commands;
mod diagnostics;
mod logic;
mod marks;
mod net;
mod store;
mod tracking;
mod window;

pub(crate) use eh2_core::{GameEvent, LogRecord};
pub(crate) use logic::{GameData, RECENT_EVENTS, Settings};
pub(crate) use serde_json::{Value, json};
pub(crate) use store::{BuildList, Store, Trackers};
pub(crate) use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_window_state::AppHandleExt;

use std::collections::VecDeque;
pub(crate) use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

pub(crate) use net::*;
pub(crate) use tracking::*;
pub(crate) use window::*;

/// Erros que não aparecem na tela (o app não tem console).
pub(crate) const ERROR_LOG: &str = "eh2-app.log";
static APP_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn log_error(msg: &str) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Some(dir) = APP_DIR.get() {
        logic::append_log(&dir.join(ERROR_LOG), &format!("{} UTC {msg}", logic::utc(secs)));
    }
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
    history: Mutex<Store>,
    /// `false` = o arquivo não pôde ser lido nem copiado: não gravar por cima.
    history_writable: bool,
    builds_writable: bool,
    builds: Mutex<BuildList>,
    /// Eventos reconhecidos desde que o log foi aberto (conta a releitura da sessão) e o último deles.
    seen: Mutex<(u64, Option<LogRecord>)>,
    unknown: Mutex<Vec<(String, u32)>>,
    /// Log e posição até onde as mensagens não reconhecidas já foram anotadas.
    diagnosed: Mutex<(Option<PathBuf>, u64)>,
    update_error: Mutex<Option<String>>,
    /// Versão nova achada ao abrir ({version, notes}), para a janela que carregar depois do evento.
    update: Mutex<Option<Value>>,
}

/// Mutex envenenado (um thread caiu) não derruba o app: o dado continua utilizável.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sem console, erro de abertura e panic vão para `%TEMP%\exile-hub-2-erro.log` (o abrir.bat mostra esse arquivo).
fn error_log(msg: &str) {
    let _ = std::fs::write(std::env::temp_dir().join("exile-hub-2-erro.log"), msg);
}

fn main() {
    std::panic::set_hook(Box::new(|info| error_log(&format!("Exile Hub 2 travou: {info}"))));
    let result = tauri::Builder::default()
        // primeiro plugin: a segunda abertura só traz a janela que já existe e sai (um LogTailer)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(window_flags()).with_denylist(&["mini"]).build())
        .plugin(shortcut_plugin())
        .plugin(tauri_plugin_notification::init())
        .on_window_event(|window, event| {
            // fechar só esconde: o log continua sendo lido; sair é pelo menu da bandeja
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && TRAY_OK.load(Ordering::Relaxed)
            {
                api.prevent_close();
                let _ = window.app_handle().save_window_state(window_flags());
                let _ = window.hide();
            }
        })
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(dir.join("data"))?;
            // antes de ler os arquivos: o aviso de arquivo ilegível vai para o log
            let _ = APP_DIR.set(dir.clone());
            let data = logic::load_all(&dir.join("data"))?;
            let settings = Settings::load(&dir.join("settings.json"));
            let history = store::read_json(&dir.join("history.json"));
            let builds = store::read_json(&dir.join("builds.json"));
            let (history_writable, builds_writable) = (history.is_ok(), builds.is_ok());
            app.manage(AppState {
                history: Mutex::new(history.unwrap_or_default()),
                builds: Mutex::new(builds.unwrap_or_default()),
                history_writable,
                builds_writable,
                seen: Mutex::default(),
                unknown: Mutex::default(),
                diagnosed: Mutex::default(),
                update_error: Mutex::default(),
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
            // sem bandeja o app ainda funciona; fechar a janela encerra
            match tray(app.handle()) {
                Ok(()) => TRAY_OK.store(true, Ordering::Relaxed),
                Err(e) => error_log(&format!("Exile Hub 2 sem ícone na bandeja: {e}")),
            }
            if let Err(e) = apply_window_settings(app.handle()) {
                log_error(&e);
            }
            start_log(app.handle());
            tauri::async_runtime::spawn(check_app_update(app.handle().clone()));
            let st = app.state::<AppState>();
            let checked = std::fs::metadata(st.dir.join(DATA_CHECK_FILE)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if checked.is_none_or(|age| age >= DATA_CHECK_EVERY) {
                let app = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = update_data_files(&app) {
                        log_error(&format!("dados: {e}"));
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            marks::build_code,
            diagnostics::clear_errors,
            diagnostics::check_update_now,
            backup::export_history,
            backup::import_history,
            backup::export_build,
            backup::archive_character,
            backup::reprocess,
            backup::unarchive_character,
            backup::export_diagnostics,
            marks::profile,
            marks::toggle_mark,
            marks::set_character_build,
            marks::set_map_note,
            marks::toggle_gem,
            marks::compare_builds,
            backup::export_csv,
            backup::export_builds,
            backup::import_builds,
            backup::backup,
            backup::list_backups,
            backup::restore_backup,
            diagnostics::open_data_dir,
            window::toggle_mini,
            commands::snapshot,
            commands::save_settings,
            commands::import_build,
            commands::builds,
            commands::open_build,
            commands::remove_build,
            commands::copy_text,
            diagnostics::diagnostics,
            commands::install_update,
            commands::update_data,
            commands::bug_report,
            commands::read_waystone,
            commands::clipboard_text
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        error_log(&format!("Exile Hub 2 não abriu: {e}"));
        std::process::exit(1);
    }
}
