//! Janela e ícone na bandeja.
use crate::*;
use tauri::{WebviewUrl, WebviewWindowBuilder};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_window_state::StateFlags;

const HOTKEY: &str = "CommandOrControl+Shift+H";
const MINI_HOTKEY: &str = "CommandOrControl+Shift+M";
const TRAY_ID: &str = "main";

// ---------- janela e bandeja ----------

/// Sem `VISIBLE`: fechar esconde na bandeja e a próxima abertura tem de mostrar a janela.
pub(crate) fn window_flags() -> StateFlags {
    StateFlags::all() & !StateFlags::VISIBLE
}

pub(crate) fn set_on_top(app: &AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_always_on_top(on);
    }
}

pub(crate) fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Sem ícone na bandeja não haveria como sair: aí fechar a janela encerra o app.
pub(crate) static TRAY_OK: AtomicBool = AtomicBool::new(false);

pub(crate) fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let mini = MenuItem::with_id(app, "mini", "Modo compacto", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Exile Hub 2")
        .menu(&Menu::with_items(app, &[&open, &mini, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => show_window(app),
            "quit" => app.exit(0),
            "mini" => spawn_toggle_mini(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = e {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub(crate) fn set_tooltip(app: &AppHandle, text: &str) {
    // sem esperar a resposta: quem chama segura `states`, e um comando na thread principal pode estar esperando por ele
    let (handle, text) = (app.clone(), text.to_owned());
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(text));
        }
    });
}

/// Janela pequena à parte: a principal mantém o tamanho dela.
#[tauri::command]
pub(crate) async fn toggle_mini(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("mini") {
        return w.close().map_err(|e| e.to_string());
    }
    WebviewWindowBuilder::new(&app, "mini", WebviewUrl::App("index.html#mini".into()))
        .title("Exile Hub 2 — compacto")
        .inner_size(320.0, 170.0)
        .min_inner_size(240.0, 120.0)
        .always_on_top(true)
        .build()
        .map(|_| ())
        .map_err(|e| format!("Não deu para abrir o modo compacto: {e}"))
}

pub(crate) fn shortcut_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            if MINI_HOTKEY.parse::<Shortcut>().is_ok_and(|m| m == *shortcut) {
                return spawn_toggle_mini(app);
            }
            match app.get_webview_window("main") {
                Some(w) if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) => {
                    let _ = w.hide();
                }
                _ => show_window(app),
            }
        })
        .build()
}

/// "Sempre no topo" e o atalho. O erro é o atalho já usado por outro programa: o resto vale.
pub(crate) fn apply_window_settings(app: &AppHandle) -> Result<(), String> {
    let settings = lock(&app.state::<AppState>().settings).clone();
    set_on_top(app, settings.on_top);
    let keys = app.global_shortcut();
    let _ = keys.unregister_all();
    if !settings.hotkey {
        return Ok(());
    }
    // um atalho ocupado não impede o outro
    let failed: Vec<String> = [(HOTKEY, "Ctrl+Shift+H"), (MINI_HOTKEY, "Ctrl+Shift+M")]
        .into_iter()
        .filter_map(|(keys_text, label)| keys.register(keys_text).err().map(|e| format!("{label} ({e})")))
        .collect();
    if failed.is_empty() { Ok(()) } else { Err(format!("Salvo, mas não deu para registrar o atalho {}.", failed.join(" e "))) }
}

/// Criar janela na thread principal trava no Windows: sempre por fora dela.
fn spawn_toggle_mini(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = toggle_mini(app).await {
            log_error(&e);
        }
    });
}
