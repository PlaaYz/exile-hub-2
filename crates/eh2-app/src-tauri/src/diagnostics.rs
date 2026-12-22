//! Diagnóstico do log, pasta de dados e checagem de atualização.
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

#[tauri::command]
pub(crate) fn clear_errors(st: State<'_, AppState>) -> Result<(), String> {
    match std::fs::remove_file(st.dir.join(ERROR_LOG)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Não deu para limpar: {e}")),
        _ => Ok(()),
    }
}

#[tauri::command]
pub(crate) async fn check_update_now(app: AppHandle) -> Result<String, String> {
    Ok(match check_app_update(app).await? {
        Some(version) => format!("Versão {version} disponível."),
        None => "Você está na versão mais nova publicada.".into(),
    })
}
