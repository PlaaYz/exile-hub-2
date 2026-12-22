//! Exportar, importar, fazer backup e restaurar.
use crate::commands::save_builds;
use crate::*;
use serde::{Deserialize, Serialize};
use store::BuildList;

/// Tudo que o usuário quer levar para outro PC ou recuperar depois.
#[derive(Serialize, Deserialize)]
struct Backup {
    history: Store,
    builds: BuildList,
    settings: Settings,
}

fn backups_dir(st: &AppState) -> Result<PathBuf, String> {
    let dir = st.dir.join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Não deu para criar a pasta de backups: {e}"))?;
    Ok(dir)
}

fn stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    logic::utc(secs).replace([' ', ':'], "-")
}

/// Só um nome de arquivo dentro da pasta de backups: nada de caminho.
fn in_backups(st: &AppState, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") {
        return Err("Nome de arquivo inválido.".into());
    }
    Ok(backups_dir(st)?.join(name))
}

fn write_new(st: &AppState, prefix: &str, ext: &str, text: &str) -> Result<String, String> {
    let path = backups_dir(st)?.join(format!("{prefix}-{}.{ext}", stamp()));
    std::fs::write(&path, text).map_err(|e| format!("Não deu para gravar: {e}"))?;
    Ok(path.display().to_string())
}

fn backup_text(st: &AppState) -> Result<String, String> {
    let all = Backup { history: lock(&st.history).clone(), builds: lock(&st.builds).clone(), settings: lock(&st.settings).clone() };
    serde_json::to_string(&all).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn export_csv(st: State<'_, AppState>) -> Result<String, String> {
    let history = lock(&st.states).get("endgame").and_then(|e| e["history"].as_array().cloned()).unwrap_or_default();
    write_new(&st, "mapas", "csv", &logic::maps_csv(&history))
}

#[tauri::command]
pub(crate) fn export_builds(st: State<'_, AppState>) -> Result<String, String> {
    let text = serde_json::to_string(&*lock(&st.builds)).map_err(|e| e.to_string())?;
    write_new(&st, "builds", "json", &text)
}

/// Soma as builds do arquivo às guardadas (as repetidas não duplicam).
#[tauri::command]
pub(crate) fn import_builds(st: State<'_, AppState>, name: String) -> Result<usize, String> {
    let text = std::fs::read_to_string(in_backups(&st, &name)?).map_err(|e| format!("Não deu para ler: {e}"))?;
    let other: BuildList = serde_json::from_str(&text).map_err(|_| "Esse arquivo não é uma lista de builds.")?;
    let mut list = lock(&st.builds);
    let mut next = list.clone();
    let before = next.builds.len();
    for b in other.builds {
        next.add(b.name, b.xml);
    }
    next.last = list.last;
    save_builds(&st, &next)?;
    let added = next.builds.len() - before;
    *list = next;
    Ok(added)
}

#[tauri::command]
pub(crate) fn backup(st: State<'_, AppState>) -> Result<String, String> {
    write_new(&st, "backup", "json", &backup_text(&st)?)
}

#[tauri::command]
pub(crate) fn list_backups(st: State<'_, AppState>) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(backups_dir(&st)?).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".json")).collect();
    names.sort_by(|a, b| b.cmp(a));
    Ok(names)
}

/// Troca histórico, builds e configurações pelos do arquivo, depois de guardar uma cópia do que existe.
#[tauri::command]
pub(crate) fn restore_backup(app: AppHandle, st: State<'_, AppState>, name: String) -> Result<String, String> {
    if !st.history_writable || !st.builds_writable {
        return Err("Os arquivos atuais não puderam ser lidos; nada foi trocado.".into());
    }
    let text = std::fs::read_to_string(in_backups(&st, &name)?).map_err(|e| format!("Não deu para ler: {e}"))?;
    let new: Backup = serde_json::from_str(&text).map_err(|_| "Esse arquivo não é um backup do Exile Hub 2.")?;
    let kept = write_new(&st, "antes-de-restaurar", "json", &backup_text(&st)?)?;
    let swap = || -> Result<(), String> {
        // com `states` preso, a thread do log vê o stop antes de gravar qualquer coisa
        let _states = lock(&st.states);
        lock(&st.log_stop).store(true, Ordering::Relaxed);
        store::write_json(&st.dir.join("history.json"), &new.history)?;
        save_builds(&st, &new.builds)?;
        store::write_json(&st.dir.join("settings.json"), &new.settings)?;
        *lock(&st.history) = new.history;
        *lock(&st.builds) = new.builds;
        *lock(&st.settings) = new.settings;
        Ok(())
    };
    let done = swap();
    // o atalho ocupado não desfaz a restauração
    if let Err(e) = apply_window_settings(&app) {
        log_error(&e);
    }
    start_log(&app);
    done.map(|()| kept)
}
