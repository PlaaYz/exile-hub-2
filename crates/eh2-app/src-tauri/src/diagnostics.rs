//! Diagnóstico do log e da pasta de dados.
use crate::*;

#[tauri::command]
pub(crate) fn open_data_dir(st: State<'_, AppState>) -> Result<(), String> {
    std::process::Command::new("explorer").arg(&st.dir).spawn().map(|_| ()).map_err(|e| format!("Não deu para abrir a pasta: {e}"))
}

#[tauri::command]
pub(crate) fn diagnostics(st: State<'_, AppState>) -> Value {
    let size = lock(&st.log_path).as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
    let seen = lock(&st.seen);
    let errors = std::fs::read_to_string(st.dir.join(ERROR_LOG)).unwrap_or_default();
    let errors: Vec<&str> = errors.lines().rev().take(5).collect();
    json!({ "size": size, "count": seen.0, "last": seen.1, "unknown": *lock(&st.unknown), "errors": errors })
}
