//! Exportar, importar, fazer backup, restaurar, arquivar e reprocessar.
use crate::commands::save_builds;
use crate::*;
use eh2_core::{LogTailer, SESSION_MARK};
use serde::{Deserialize, Serialize};
use std::io::Write;
use store::BuildList;

const HISTORY_KIND: &str = "exile-hub-2/history";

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

fn read_backup_file(st: &AppState, name: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(in_backups(st, name)?).map_err(|e| format!("Não deu para ler: {e}"))?;
    serde_json::from_str(&text).map_err(|_| "Esse arquivo não é um JSON válido.".into())
}

/// Cria `<prefixo>-<data>.<ext>` sem nunca passar por cima de um que já exista.
pub(crate) fn create_unique(dir: &Path, prefix: &str, stamp: &str, ext: &str, text: &str) -> Result<PathBuf, String> {
    for n in 1..100 {
        let suffix = if n == 1 { String::new() } else { format!("-{n}") };
        let path = dir.join(format!("{prefix}-{stamp}{suffix}.{ext}"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => return file.write_all(text.as_bytes()).map(|()| path).map_err(|e| format!("Não deu para gravar: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Não deu para gravar: {e}")),
        }
    }
    Err("Há arquivos demais com essa data na pasta de backups.".into())
}

fn write_new(st: &AppState, prefix: &str, ext: &str, text: &str) -> Result<String, String> {
    create_unique(&backups_dir(st)?, prefix, &stamp(), ext, text).map(|p| p.display().to_string())
}

/// Grava todos em `.tmp` antes de trocar qualquer um; se a troca parar no meio, devolve os antigos.
pub(crate) fn swap_files(dir: &Path, new: &[(&str, String)], old: &[(&str, String)]) -> Result<(), String> {
    let write = |files: &[(&str, String)]| -> std::io::Result<()> {
        for (name, text) in files {
            std::fs::write(dir.join(format!("{name}.tmp")), text)?;
        }
        files.iter().try_for_each(|(name, _)| std::fs::rename(dir.join(format!("{name}.tmp")), dir.join(name)))
    };
    write(new).map_err(|e| {
        let _ = write(old);
        format!("Não deu para gravar os arquivos restaurados: {e}")
    })
}

fn files_of(history: &Store, builds: &BuildList, settings: &Settings) -> Result<[(&'static str, String); 3], String> {
    let json = |v: Result<String, serde_json::Error>| v.map_err(|e| e.to_string());
    Ok([
        ("history.json", json(serde_json::to_string(history))?),
        ("builds.json", json(serde_json::to_string(builds))?),
        ("settings.json", json(serde_json::to_string(settings))?),
    ])
}

fn backup_text(history: &Store, builds: &BuildList, settings: &Settings) -> Result<String, String> {
    let all = Backup { history: history.clone(), builds: builds.clone(), settings: settings.clone() };
    serde_json::to_string(&all).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn export_csv(st: State<'_, AppState>) -> Result<String, String> {
    let maps: Vec<Value> = {
        let history = lock(&st.history);
        let saved = history.characters.get(&history.active);
        saved.map(|s| s.endgame.history.iter().filter_map(|m| serde_json::to_value(m).ok()).collect()).unwrap_or_default()
    };
    write_new(&st, "mapas", "csv", &logic::maps_csv(&maps))
}

#[tauri::command]
pub(crate) fn export_history(st: State<'_, AppState>) -> Result<String, String> {
    let text = {
        let history = lock(&st.history);
        let saved = history.characters.get(&history.active).cloned().unwrap_or_default();
        json!({ "kind": HISTORY_KIND, "maps": saved.endgame.history, "bosses": saved.bosses.history }).to_string()
    };
    write_new(&st, "historico", "json", &text)
}

#[tauri::command]
pub(crate) fn import_history(app: AppHandle, st: State<'_, AppState>, name: String) -> Result<usize, String> {
    let mut file = read_backup_file(&st, &name)?;
    if file["kind"] != HISTORY_KIND {
        return Err("Esse arquivo não é um histórico exportado.".into());
    }
    let maps = serde_json::from_value(file["maps"].take()).map_err(|_| "Os mapas do arquivo estão ilegíveis.")?;
    let bosses = serde_json::from_value(file["bosses"].take()).map_err(|_| "As lutas do arquivo estão ilegíveis.")?;
    change_store(&app, |history| Ok(history.merge_history(maps, bosses)))
}

#[tauri::command]
pub(crate) fn export_builds(st: State<'_, AppState>) -> Result<String, String> {
    let text = serde_json::to_string(&*lock(&st.builds)).map_err(|e| e.to_string())?;
    write_new(&st, "builds", "json", &text)
}

#[tauri::command]
pub(crate) fn export_build(st: State<'_, AppState>, id: u64) -> Result<String, String> {
    let mut one = lock(&st.builds).clone();
    one.builds.retain(|b| b.id == id);
    one.last = None;
    if one.builds.is_empty() {
        return Err("Essa build não está mais guardada.".into());
    }
    write_new(&st, "build", "json", &serde_json::to_string(&one).map_err(|e| e.to_string())?)
}

/// Soma as builds do arquivo às guardadas (as repetidas não duplicam e as marcações se juntam).
#[tauri::command]
pub(crate) fn import_builds(st: State<'_, AppState>, name: String) -> Result<usize, String> {
    let file = read_backup_file(&st, &name)?;
    if !file["builds"].is_array() {
        return Err("Esse arquivo não é uma lista de builds.".into());
    }
    let other: BuildList = serde_json::from_value(file).map_err(|_| "Esse arquivo não é uma lista de builds.")?;
    let mut list = lock(&st.builds);
    let mut next = list.clone();
    let added = next.merge(other);
    save_builds(&st, &next)?;
    *list = next;
    Ok(added)
}

#[tauri::command]
pub(crate) fn backup(st: State<'_, AppState>) -> Result<String, String> {
    let text = backup_text(&lock(&st.history), &lock(&st.builds), &lock(&st.settings))?;
    write_new(&st, "backup", "json", &text)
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
    let new: Backup = serde_json::from_value(read_backup_file(&st, &name)?).map_err(|_| "Esse arquivo não é um backup do Exile Hub 2.")?;
    let current = backup_text(&lock(&st.history), &lock(&st.builds), &lock(&st.settings))?;
    let kept = write_new(&st, "antes-de-restaurar", "json", &current)?;
    let done = change_store(&app, |history| {
        let mut builds = lock(&st.builds);
        let mut settings = lock(&st.settings);
        let old = files_of(history, &builds, &settings)?;
        swap_files(&st.dir, &files_of(&new.history, &new.builds, &new.settings)?, &old)?;
        *history = new.history;
        *builds = new.builds;
        *settings = new.settings;
        Ok(())
    });
    // o atalho ocupado não desfaz a restauração
    if let Err(e) = apply_window_settings(&app) {
        log_error(&e);
    }
    let _ = app.emit("settings://state", lock(&st.settings).clone());
    done.map(|()| kept)
}

/// Encerra a jornada do personagem atual e começa outra com o mesmo nome.
#[tauri::command]
pub(crate) fn archive_character(app: AppHandle, date: String) -> Result<String, String> {
    change_store(&app, |history| history.archive(&date))
}

/// Volta a usar uma jornada arquivada, com o nome que ela tinha.
#[tauri::command]
pub(crate) fn unarchive_character(app: AppHandle, st: State<'_, AppState>, title: String, date: String) -> Result<String, String> {
    let name = change_store_then(
        &app,
        |history| history.unarchive(&title, &date),
        |st, name| {
            let mut settings = lock(&st.settings);
            let mut next = settings.clone();
            next.character = name.clone();
            store::write_json(&st.dir.join("settings.json"), &next)?;
            *settings = next;
            Ok(())
        },
    )?;
    let _ = app.emit("settings://state", lock(&st.settings).clone());
    Ok(name)
}

/// Conta de novo a sessão do jogo em andamento, com os dados atuais do app.
#[tauri::command]
pub(crate) fn reprocess(app: AppHandle, st: State<'_, AppState>) -> Result<(), String> {
    let path = lock(&st.log_path).clone().ok_or("Nenhum log encontrado.")?;
    // o que a releitura vai ver primeiro precisa ser o começo da sessão guardada
    let lines = LogTailer::open_session(path).poll_lines().unwrap_or_default();
    let first = session_start(&lines)?;
    change_store(&app, |history| history.rewind(first))
}

/// A linha que abre a sessão relida, ou por que não dá para reprocessar.
fn session_start(lines: &[String]) -> Result<&str, &'static str> {
    let first = lines.first().ok_or("Não consegui ler o log; nada foi mudado.")?;
    if !first.contains(SESSION_MARK) {
        return Err("Não achei o começo da sessão do jogo nos últimos 64 MB do log; nada foi mudado.");
    }
    Ok(first)
}

#[tauri::command]
pub(crate) fn export_diagnostics(st: State<'_, AppState>, text: String) -> Result<String, String> {
    write_new(&st, "diagnostico", "txt", &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprocess_says_why_it_cannot_run() {
        let line = |t: &str| format!("2026/05/19 12:00:00 {t}");
        assert!(session_start(&[]).unwrap_err().contains("ler o log"));
        assert!(session_start(&[line("1 2 [INFO Client 1] : x")]).unwrap_err().contains("64 MB"));
        let open = [line(SESSION_MARK)];
        assert_eq!(session_start(&open).unwrap(), open[0]);
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eh2-backup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn same_second_does_not_overwrite() {
        let dir = temp("unique");
        let a = create_unique(&dir, "backup", "x", "json", "1").unwrap();
        let b = create_unique(&dir, "backup", "x", "json", "2").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(a).unwrap(), "1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_restore_keeps_the_old_files() {
        let dir = temp("swap");
        let files = |a: &str, b: &str| [("history.json", a.to_owned()), ("builds.json", b.to_owned())];
        swap_files(&dir, &files("h1", "b1"), &[]).unwrap();
        // uma pasta no lugar do segundo arquivo faz a troca parar depois do primeiro
        std::fs::remove_file(dir.join("builds.json")).unwrap();
        std::fs::create_dir_all(dir.join("builds.json/x")).unwrap();
        assert!(swap_files(&dir, &files("h2", "b2"), &files("h1", "b1")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("history.json")).unwrap(), "h1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_round_trip() {
        let mut history = Store::default();
        history.switch("Exile");
        history.profile().done.insert("k".into());
        let mut builds = BuildList::default();
        builds.add("a".into(), "<a/>".into());
        let text = backup_text(&history, &builds, &Settings { character: "Exile".into(), ..Default::default() }).unwrap();
        let back: Backup = serde_json::from_str(&text).unwrap();
        assert!(back.history.profiles["exile"].done.contains("k"));
        assert_eq!((back.builds.builds.len(), back.settings.character.as_str()), (1, "Exile"));
        assert!(serde_json::from_str::<Backup>("{}").is_err());
    }
}
