//! Comandos que a janela chama.
use crate::*;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_updater::UpdaterExt;

// ---------- comandos ----------

#[tauri::command]
pub(crate) fn snapshot(st: State<'_, AppState>) -> Value {
    json!({
        "app_version": logic::APP_VERSION,
        "settings": *lock(&st.settings),
        "log_path": lock(&st.log_path).as_ref().map(|p| p.display().to_string()),
        "states": *lock(&st.states),
        "update": lock(&st.update).clone(),
        "update_error": lock(&st.update_error).clone(),
        "data": st.data.versions.iter().map(|(n, v, o)| json!({ "name": n, "game_version": v, "local": o })).collect::<Vec<_>>(),
    })
}

#[tauri::command]
pub(crate) fn save_settings(app: AppHandle, st: State<'_, AppState>, settings: Settings) -> Result<Option<String>, String> {
    let old = lock(&st.settings).clone();
    store::write_json(&st.dir.join("settings.json"), &settings)?;
    let restart = settings.log_path != old.log_path || settings.character != old.character;
    *lock(&st.settings) = settings;
    let window = apply_window_settings(&app);
    // reiniciar zera os trackers: só se o log ou o personagem mudou, ou o log ainda não foi achado
    if restart || lock(&st.log_path).is_none() {
        start_log(&app);
    }
    let _ = app.emit("settings://state", lock(&st.settings).clone());
    // o arquivo já foi gravado: falha no atalho é aviso, não erro
    Ok(window.err())
}

/// Código do PoB, XML ou link de um site conhecido (o app baixa só esses). A build fica guardada.
#[tauri::command]
pub(crate) async fn import_build(app: AppHandle, text: String) -> Result<Value, String> {
    let (build, xml) = tauri::async_runtime::spawn_blocking(move || {
        let text = text.trim();
        let code = match eh2_builds::raw_code_url(text) {
            Some(url) => download(&url)?,
            None if text.starts_with("http") => return Err("Link de um site que o app não conhece. Cole o código do PoB.".into()),
            None => text.to_owned(),
        };
        let code = code.trim();
        let xml = if code.starts_with('<') { code.to_owned() } else { eh2_builds::decode_code(code).map_err(|e| e.to_string())? };
        let build = eh2_builds::Build::from_xml(&xml).map_err(|e| e.to_string())?;
        Ok::<_, String>((build, xml))
    })
    .await
    .map_err(|e| e.to_string())??;
    let name = format!(
        "{}, nível {}{}",
        build.ascendancy.as_deref().unwrap_or(&build.class),
        build.level,
        build.main_skill.as_ref().map(|s| format!(" — {s}")).unwrap_or_default()
    );
    let st = app.state::<AppState>();
    let mut list = lock(&st.builds);
    let mut next = list.clone();
    let id = next.add(name, xml);
    save_builds(&st, &next)?;
    // reimportar uma build guardada mantém o que já estava marcado
    let done = next.builds.iter().find(|b| b.id == id).map(|b| b.done_gems.clone()).unwrap_or_default();
    *list = next;
    Ok(build_view(id, &build, &done))
}

/// A build com o cabeçalho de cada item já separado.
fn build_view(id: u64, build: &eh2_builds::Build, done_gems: &std::collections::BTreeSet<String>) -> Value {
    let items: Vec<Value> =
        build.items.iter().map(|i| json!({ "slot": i.slot, "text": i.text, "head": eh2_core::parse_item_text(&i.text) })).collect();
    let mut view = json!({ "id": id, "build": build, "done_gems": done_gems });
    view["build"]["items"] = items.into();
    view
}

#[tauri::command]
pub(crate) fn builds(st: State<'_, AppState>) -> Value {
    let list = lock(&st.builds);
    json!({ "last": list.last, "items": list.builds.iter().map(|b| json!({ "id": b.id, "name": b.name })).collect::<Vec<_>>() })
}

#[tauri::command]
pub(crate) fn open_build(st: State<'_, AppState>, id: u64) -> Result<Value, String> {
    let mut list = lock(&st.builds);
    let saved = list.builds.iter().find(|b| b.id == id).ok_or("Essa build não está mais guardada.")?;
    let (xml, done_gems) = (saved.xml.clone(), saved.done_gems.clone());
    let build = eh2_builds::Build::from_xml(&xml).map_err(|e| e.to_string())?;
    // lembrar a última aberta não é motivo para não mostrar a build
    let mut next = list.clone();
    next.last = Some(id);
    if save_builds(&st, &next).is_ok() {
        *list = next;
    }
    Ok(build_view(id, &build, &done_gems))
}

#[tauri::command]
pub(crate) fn remove_build(app: AppHandle, st: State<'_, AppState>, id: u64) -> Result<(), String> {
    let mut list = lock(&st.builds);
    let mut next = list.clone();
    next.remove(id);
    save_builds(&st, &next)?;
    *list = next;
    drop(list);
    // nenhum personagem continua apontando para a build removida
    {
        let mut history = lock(&st.history);
        history.profiles.values_mut().filter(|p| p.build == Some(id)).for_each(|p| p.build = None);
        // a build já saiu; se isto falhar, fica registrado e a tela ignora o apontamento vazio
        let _ = save_history(&st, &history);
    }
    emit_profile(&app);
    Ok(())
}

pub(crate) fn save_builds(st: &AppState, list: &BuildList) -> Result<(), String> {
    if !st.builds_writable {
        return Err("Não deu para ler o arquivo das builds guardadas; nada foi gravado por cima dele.".into());
    }
    store::write_json(&st.dir.join("builds.json"), list)
}

/// Só a pedido do usuário (botão de copiar item).
#[tauri::command]
pub(crate) fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    app.clipboard().write_text(text).map_err(|e| format!("Não deu para copiar: {e}"))
}

/// Texto de um waystone copiado no jogo (Ctrl+C). O app só lê o que o usuário colou.
#[tauri::command]
pub(crate) fn read_waystone(app: AppHandle, st: State<'_, AppState>, text: String) -> Result<Value, String> {
    let w = eh2_core::parse_item_text(&text)
        .and_then(|item| eh2_endgame::parse_waystone(&item))
        .ok_or("Não reconheci um waystone nesse texto.")?;
    {
        let mut history = lock(&st.history);
        history.add_waystone(&text);
        // a leitura vale mesmo que a lista não seja gravada
        let _ = save_history(&st, &history);
    }
    emit_profile(&app);
    Ok(json!({ "area_level": st.data.endgame.area_level(w.tier), "waystone": w }))
}

/// Baixa e instala a versão nova (assinatura conferida pelo plugin) e reinicia o app.
#[tauri::command]
pub(crate) async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| format!("Não deu para buscar a atualização: {e}"))?;
    let update = update.ok_or("Nenhuma versão nova.")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| format!("Não deu para instalar a atualização: {e}"))?;
    app.restart()
}

/// Botão "Buscar dados novos": devolve os arquivos trocados (valem na próxima abertura).
#[tauri::command]
pub(crate) async fn update_data(app: AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || update_data_files(&app)).await.map_err(|e| e.to_string())?
}

/// Copia o relatório para o clipboard e salva em `<app_data>/relatorio-bug.txt`. Nada vai pela rede.
#[tauri::command]
pub(crate) fn bug_report(app: AppHandle, st: State<'_, AppState>) -> Result<String, String> {
    let text = logic::bug_report(&st.data.versions, lock(&st.recent).iter());
    let file = st.dir.join("relatorio-bug.txt");
    std::fs::write(&file, &text).map_err(|e| format!("Não deu para salvar o relatório: {e}"))?;
    app.clipboard().write_text(text).map_err(|e| format!("Relatório salvo, mas não deu para copiar: {e}"))?;
    Ok(file.display().to_string())
}

/// Área de transferência, só quando o usuário clica em "Colar e ler".
#[tauri::command]
pub(crate) fn clipboard_text(app: AppHandle) -> Result<String, String> {
    app.clipboard().read_text().map_err(|e| format!("Não deu para ler a área de transferência: {e}"))
}
