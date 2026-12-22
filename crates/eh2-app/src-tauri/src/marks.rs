//! O que o usuário marca: passos, build do personagem, waystone e gemas.
use crate::commands::save_builds;
use crate::*;
use store::MapNote;

#[tauri::command]
pub(crate) fn profile(st: State<'_, AppState>) -> Value {
    lock(&st.history).profile_view()
}

/// Marca ou desmarca um passo ou bônus do personagem atual.
#[tauri::command]
pub(crate) fn toggle_mark(app: AppHandle, st: State<'_, AppState>, key: String, on: bool) {
    {
        let mut history = lock(&st.history);
        let done = &mut history.profile().done;
        if on {
            done.insert(key);
        } else {
            done.remove(&key);
        }
        save_history(&st, &history);
    }
    emit_profile(&app);
}

#[tauri::command]
pub(crate) fn set_character_build(app: AppHandle, st: State<'_, AppState>, id: Option<u64>) {
    {
        let mut history = lock(&st.history);
        history.profile().build = id;
        save_history(&st, &history);
    }
    emit_profile(&app);
}

#[tauri::command]
pub(crate) fn set_map_note(app: AppHandle, st: State<'_, AppState>, key: String, tier: u8, mods: Vec<String>) {
    {
        let mut history = lock(&st.history);
        history.note_map(key, MapNote { tier, mods });
        save_history(&st, &history);
    }
    emit_profile(&app);
}

#[tauri::command]
pub(crate) fn toggle_gem(st: State<'_, AppState>, id: u64, key: String, on: bool) -> Result<(), String> {
    let mut list = lock(&st.builds);
    let mut next = list.clone();
    let build = next.builds.iter_mut().find(|b| b.id == id).ok_or("Essa build não está mais guardada.")?;
    if on {
        build.done_gems.insert(key);
    } else {
        build.done_gems.remove(&key);
    }
    save_builds(&st, &next)?;
    *list = next;
    Ok(())
}

#[tauri::command]
pub(crate) fn compare_builds(st: State<'_, AppState>, a: u64, b: u64) -> Result<Value, String> {
    let list = lock(&st.builds);
    let get = |id: u64| {
        let xml = &list.builds.iter().find(|x| x.id == id).ok_or("Essa build não está mais guardada.")?.xml;
        eh2_builds::Build::from_xml(xml).map_err(|e| e.to_string())
    };
    Ok(logic::compare_builds(&get(a)?, &get(b)?))
}
