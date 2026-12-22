//! Downloads e atualização do app e dos dados.
use crate::*;
use tauri_plugin_updater::UpdaterExt;

const MAX_REDIRECTS: usize = 3;
pub(crate) const DATA_CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Checagem automática de dados novos: no máximo uma vez por dia (hora guardada no mtime deste arquivo).
pub(crate) const DATA_CHECK_FILE: &str = "data-check.txt";

// ---------- rede (links de build e dados) ----------

/// Download (link de build ou dados): segue até 3 redirecionamentos, só para o mesmo host.
pub(crate) fn download(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).redirects(0).user_agent(&logic::user_agent()).build();
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let resp = match agent.get(&url).call() {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(e.to_string()),
        };
        let status = resp.status();
        if !(300..=399).contains(&status) {
            let body = resp.into_string().map_err(|e| e.to_string())?;
            return ok_body(&url, status, body);
        }
        let location = resp.header("Location").unwrap_or_default().to_owned();
        url = logic::same_host_redirect(&url, &location)?;
    }
    Err(format!("Redirecionamentos demais (mais de {MAX_REDIRECTS}) ao baixar {url}."))
}

pub(crate) fn ok_body(url: &str, status: u16, body: String) -> Result<String, String> {
    match status {
        200..=299 => Ok(body),
        s => Err(format!("{url} respondeu HTTP {s}.")),
    }
}

// ---------- atualização (app e dados) ----------

/// Uma checagem ao abrir; erro de rede só vai para o log.
pub(crate) async fn check_app_update(app: AppHandle) -> Result<Option<String>, String> {
    let found = match app.updater() {
        Ok(u) => u.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let st = app.state::<AppState>();
    match found {
        Ok(found) => {
            *lock(&st.update_error) = None;
            let _ = app.emit("update://error", "");
            let Some(u) = found else { return Ok(None) };
            let info = json!({ "version": u.version, "notes": u.body });
            *lock(&st.update) = Some(info.clone());
            let _ = app.emit("update://available", info);
            Ok(Some(u.version))
        }
        Err(e) => {
            let text = format!("Não deu para checar atualização: {e}");
            log_error(&text);
            *lock(&st.update_error) = Some(text.clone());
            let _ = app.emit("update://error", &text);
            Err(text)
        }
    }
}

/// Baixa `data/*.json` do repositório e grava em `<app_data>/data` só o que parsear e tiver `revision` maior.
/// Escreve num `.tmp` e renomeia: nunca fica arquivo quebrado. Vale na próxima abertura.
pub(crate) fn update_data_files(app: &AppHandle) -> Result<Vec<String>, String> {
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
    for e in &errors {
        log_error(&format!("dados: {e}"));
    }
    // marca a checagem do dia só quando deu certo: abrir sem internet não trava por 24 h
    if errors.is_empty() {
        let _ = std::fs::write(st.dir.join(DATA_CHECK_FILE), "");
    }
    Ok(changed)
}
