//! O que o usuário marca: passos, build do personagem, waystone e gemas. Se não der para gravar, nada muda.
use crate::commands::save_builds;
use crate::*;
use store::MapNote;

fn change_profile(app: &AppHandle, change: impl FnOnce(&mut Store)) -> Result<(), String> {
    let st = app.state::<AppState>();
    {
        let mut history = lock(&st.history);
        let mut next = history.clone();
        change(&mut next);
        save_history(&st, &next)?;
        *history = next;
    }
    emit_profile(app);
    Ok(())
}

#[tauri::command]
pub(crate) fn profile(st: State<'_, AppState>) -> Value {
    lock(&st.history).profile_view()
}

/// Marca ou desmarca um passo, bônus ou chefe do personagem atual.
#[tauri::command]
pub(crate) fn toggle_mark(app: AppHandle, key: String, on: bool) -> Result<(), String> {
    change_profile(&app, |history| {
        let done = &mut history.profile().done;
        if on {
            done.insert(key);
        } else {
            done.remove(&key);
        }
    })
}

#[tauri::command]
pub(crate) fn set_character_build(app: AppHandle, id: Option<u64>) -> Result<(), String> {
    change_profile(&app, |history| history.profile().build = id)
}

#[tauri::command]
pub(crate) fn set_map_note(app: AppHandle, key: String, tier: u8, mods: Vec<String>) -> Result<(), String> {
    change_profile(&app, |history| history.note_map(key, MapNote { tier, mods }))
}

/// Marca uma gema (`grupo-posição`) ou um item (`item|slot`) como pronto.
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

/// O código do PoB refeito a partir do XML guardado.
#[tauri::command]
pub(crate) fn build_code(st: State<'_, AppState>, id: u64) -> Result<String, String> {
    let list = lock(&st.builds);
    let build = list.builds.iter().find(|b| b.id == id).ok_or("Essa build não está mais guardada.")?;
    Ok(eh2_builds::encode_code(&build.xml))
}
