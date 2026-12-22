// A janela só mostra estado e chama comandos; toda regra de jogo fica no Rust.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Settings = { log_path: string; league: string; contact: string; shortcut: string; character: string };
type Zone = { area_id: string; name: string; level: number; steps: string[] };
type CampaignState = { act: number | null; zone: Zone | null; next_zone: Zone | null; character_level: number | null; area_level: number | null; level_gap: number | null };
type MapSession = { area_id: string; name: string | null; area_level: number; tier: number | null; duration_secs: number; deaths: number };
type EndgameState = { current: MapSession | null; history: MapSession[] };
type BossSession = { boss: string; area_level: number; attempts: number; deaths: number; duration_secs: number; outcome: "unknown" | "killed" };
type BossState = { current: BossSession | null; history: BossSession[] };
type Snapshot = {
  app_version: string;
  settings: Settings;
  log_path: string | null;
  shortcut_error: string | null;
  update: Update | null;
  states: { campaign?: CampaignState; endgame?: EndgameState; bosses?: BossState };
  data: { name: string; game_version: string; local: boolean }[];
};
type Build = {
  class: string; ascendancy: string | null; level: number; main_skill: string | null; notes: string;
  skill_groups: { label: string | null; slot: string | null; enabled: boolean; gems: { name: string; level: number; quality: number; support: boolean; enabled: boolean }[] }[];
  items: { slot: string; text: string }[];
};
type PriceOut = { error: string } | { item: string; result: { prices: { amount: number; currency: string }[]; total: number; url: string } };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** Cria um elemento só com textContent: texto do log, do clipboard e da build nunca vira HTML. */
function h(tag: string, cls = "", ...kids: (Node | string | null)[]): HTMLElement {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  el.append(...kids.filter((k): k is Node | string => k !== null));
  return el;
}
const table = (head: string[], rows: (string | number)[][]) =>
  h("table", "", h("tr", "", ...head.map((c) => h("th", "", c))), ...rows.map((r) => h("tr", "", ...r.map((c) => h("td", "", String(c))))));
const dur = (s: number) => `${Math.floor(s / 60)}min ${String(s % 60).padStart(2, "0")}s`;
const show = (el: HTMLElement, ...kids: (Node | string | null)[]) => el.replaceChildren(...kids.filter((k): k is Node | string => k !== null));

// ---------- abas ----------
const tabs = [...document.querySelectorAll<HTMLButtonElement>("[role=tab]")];
function openTab(id: string) {
  for (const t of tabs) {
    t.setAttribute("aria-selected", String(t.dataset.tab === id));
    $(t.dataset.tab!).hidden = t.dataset.tab !== id;
  }
}
tabs.forEach((t) => t.addEventListener("click", () => openTab(t.dataset.tab!)));
openTab("campanha");

// ---------- trackers ----------
function renderCampaign(s: CampaignState) {
  const el = $("campanha");
  if (!s.zone) return show(el, h("h2", "", "Campanha"), h("p", "vazio", "Nenhuma zona da campanha ainda. Entre numa área com o jogo aberto."));
  const gap = s.level_gap === null ? "" : ` (${s.level_gap >= 0 ? "+" : ""}${s.level_gap} em relação à área)`;
  show(el,
    h("h2", "", `Ato ${s.act ?? "?"} — ${s.zone.name}`),
    h("p", "", `Nível da área: ${s.area_level ?? s.zone.level}. Seu nível: ${s.character_level ?? "?"}${gap}.`),
    h("div", "card", h("h3", "", "Passos"), s.zone.steps.length ? h("ol", "", ...s.zone.steps.map((p) => h("li", "", p))) : h("p", "vazio", "Sem passos para esta zona."),),
    s.next_zone ? h("p", "dica", `Próxima zona: ${s.next_zone.name} (nível ${s.next_zone.level})`) : null,
  );
}

function renderEndgame(s: EndgameState) {
  const name = (m: MapSession) => m.name ?? m.area_id;
  show($("endgame"),
    h("h2", "", "Endgame"),
    s.current
      ? h("div", "card", h("h3", "", `No mapa: ${name(s.current)}`), h("p", "", `Nível ${s.current.area_level}${s.current.tier ? `, tier ${s.current.tier}` : ""}. Tempo: ${dur(s.current.duration_secs)}. Mortes: ${s.current.deaths}.`))
      : h("p", "vazio", "Fora de mapa."),
    h("h3", "", "Histórico"),
    s.history.length ? table(["Mapa", "Nível", "Tier", "Tempo", "Mortes"], s.history.slice().reverse().map((m) => [name(m), m.area_level, m.tier ?? "—", dur(m.duration_secs), m.deaths])) : h("p", "vazio", "Nenhum mapa nesta sessão."),
  );
}

function renderBosses(s: BossState) {
  show($("bosses"),
    h("h2", "", "Chefes"),
    s.current
      ? h("div", "card", h("h3", "", s.current.boss), h("p", "", `Tentativas: ${s.current.attempts}. Mortes: ${s.current.deaths}. Tempo: ${dur(s.current.duration_secs)}.`))
      : h("p", "vazio", "Fora de arena de pinnacle."),
    h("h3", "", "Histórico"),
    s.history.length ? table(["Chefe", "Nível", "Tentativas", "Mortes", "Tempo"], s.history.slice().reverse().map((b) => [b.boss, b.area_level, b.attempts, b.deaths, dur(b.duration_secs)])) : h("p", "vazio", "Nenhuma luta nesta sessão."),
  );
}

function renderLog(path: string | null) {
  const aviso = $("aviso");
  aviso.hidden = path !== null;
  aviso.textContent = "Client.txt do Path of Exile 2 não encontrado. Indique o arquivo ou a pasta do jogo nas Configurações.";
  $("log-atual").textContent = path ? `Lendo: ${path}` : "Nenhum log encontrado.";
}

// ---------- price check ----------
const MOEDAS: Record<string, string> = { exalted: "Exalted Orb", chaos: "Chaos Orb", divine: "Divine Orb", aug: "Orb of Augmentation", transmute: "Orb of Transmutation", regal: "Regal Orb", alch: "Orb of Alchemy", vaal: "Vaal Orb", annul: "Orb of Annulment", mirror: "Mirror of Kalandra" };
function renderPrice(out: PriceOut) {
  const el = $("preco-saida");
  if ("error" in out) {
    const config = /^(Falta|Escolha a liga)/.test(out.error) ? h("button", "", "Abrir Configurações") : null;
    config?.addEventListener("click", () => openTab("config"));
    return show(el, h("p", "erro", out.error), config);
  }
  const { prices, total, url } = out.result;
  show(el,
    h("h3", "", out.item),
    h("p", "", `${total} anúncios encontrados (${prices.length} com preço).`),
    prices.length ? table(["Preço", "Moeda"], prices.map((p) => [p.amount, MOEDAS[p.currency] ?? p.currency])) : h("p", "vazio", "Nenhum anúncio com preço."),
    h("p", "dica", "Busca no site: "), h("p", "url", url),
  );
}
$("checar").addEventListener("click", () => invoke("check_price"));

// ---------- builds ----------
$("importar").addEventListener("click", async () => {
  const el = $("build-saida");
  show(el, h("p", "dica", "Importando..."));
  try {
    const b = await invoke<Build>("import_build", { text: $<HTMLTextAreaElement>("build-texto").value });
    show(el,
      h("h2", "", `${b.ascendancy ?? b.class}, nível ${b.level}`),
      b.main_skill ? h("p", "", `Skill principal: ${b.main_skill}`) : null,
      h("h3", "", "Gemas"),
      ...b.skill_groups.map((g) => h("div", "card",
        h("strong", "", `${g.label ?? g.slot ?? "Grupo"}${g.enabled ? "" : " (desligado)"}`),
        h("ul", "", ...g.gems.map((x) => h("li", x.support ? "dica" : "", `${x.name} · nível ${x.level}, qualidade ${x.quality}%${x.support ? " (suporte)" : ""}${x.enabled ? "" : " (desligada)"}`))))),
      h("h3", "", "Itens"),
      ...b.items.map((i) => h("div", "card", h("strong", "", i.slot), h("pre", "", i.text))),
      b.notes.trim() ? h("div", "card", h("h3", "", "Notas"), h("pre", "", b.notes)) : null,
    );
  } catch (e) {
    show(el, h("p", "erro", String(e)));
  }
});

// ---------- configurações ----------
const form = $<HTMLFormElement>("form-config");
const field = (n: keyof Settings) => form.elements.namedItem(n) as HTMLInputElement;
const keys: (keyof Settings)[] = ["log_path", "character", "league", "contact", "shortcut"];
function fillSettings(s: Settings) {
  keys.forEach((k) => (field(k).value = s[k]));
  $("atalho").textContent = s.shortcut;
}
form.addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const s = Object.fromEntries(keys.map((k) => [k, field(k).value.trim()])) as Settings;
  try {
    await invoke("save_settings", { settings: s });
    $("config-msg").textContent = "Salvo.";
    $("preco-saida").textContent = "";
    $("atalho").textContent = s.shortcut;
  } catch (e) {
    $("config-msg").textContent = String(e);
  }
});
$("buscar-ligas").addEventListener("click", async () => {
  try {
    const ls = await invoke<string[]>("leagues");
    show($("ligas"), ...ls.map((l) => Object.assign(document.createElement("option"), { value: l })));
    $("config-msg").textContent = `${ls.length} ligas. Escolha uma e salve.`;
  } catch (e) {
    $("config-msg").textContent = String(e);
  }
});
$("bug").addEventListener("click", async () => {
  try {
    const file = await invoke<string>("bug_report");
    alert(`Relatório copiado para a área de transferência e salvo em:\n${file}\n\nNão leva mensagens privadas, nomes de personagem nem o Client.txt.`);
  } catch (e) {
    alert(String(e));
  }
});

// ---------- atualização ----------
type Update = { version: string; notes: string | null };
function showUpdate(u: Update) {
  $("atualizacao-texto").textContent = `Versão ${u.version} disponível.`;
  if (u.notes) $("atualizacao").title = u.notes;
  $("atualizacao").hidden = false;
}
listen<Update>("update://available", (e) => showUpdate(e.payload));
$("atualizar").addEventListener("click", async () => {
  const btn = $<HTMLButtonElement>("atualizar");
  btn.disabled = true;
  $("atualizacao-texto").textContent = "Baixando…";
  try {
    await invoke("install_update"); // o app reinicia sozinho
  } catch (e) {
    $("atualizacao-texto").textContent = String(e);
    btn.disabled = false;
  }
});
const dadosAtualizados = (files: string[]) =>
  ($("dados-msg").textContent = files.length ? `Dados atualizados (${files.join(", ")}) — reabra o app.` : "Os dados já estão em dia.");
listen<string[]>("data://updated", (e) => dadosAtualizados(e.payload));
$("buscar-dados").addEventListener("click", async () => {
  $("dados-msg").textContent = "Buscando…";
  try {
    dadosAtualizados(await invoke<string[]>("update_data"));
  } catch (e) {
    $("dados-msg").textContent = String(e);
  }
});

// ---------- início ----------
listen<CampaignState>("campaign://state", (e) => renderCampaign(e.payload));
listen<EndgameState>("endgame://state", (e) => renderEndgame(e.payload));
listen<BossState>("bosses://state", (e) => renderBosses(e.payload));
listen<string | null>("log://status", (e) => renderLog(e.payload));
listen("price://busy", () => { openTab("preco"); show($("preco-saida"), h("p", "dica", "Consultando...")); });
listen<PriceOut>("price://result", (e) => { openTab("preco"); renderPrice(e.payload); });

invoke<Snapshot>("snapshot").then((s) => {
  document.title = `Exile Hub 2 ${s.app_version}`;
  fillSettings(s.settings);
  renderLog(s.log_path);
  if (s.update) showUpdate(s.update);
  if (s.shortcut_error) {
    const msg = `${s.shortcut_error}. Troque o atalho nas Configurações e salve.`;
    $("config-msg").textContent = msg;
    // em todas as abas: sem isso o Price check continua mandando apertar um atalho que não funciona
    $("atalho").textContent = "atalho com erro";
    $("preco-saida").textContent = msg;
  }
  if (s.states.campaign) renderCampaign(s.states.campaign);
  if (s.states.endgame) renderEndgame(s.states.endgame);
  if (s.states.bosses) renderBosses(s.states.bosses);
  show($("dados"), ...s.data.map((d) => h("li", "", `${d.name.replace(".json", "")}: jogo ${d.game_version.replace("poe2_production/tags/", "")}${d.local ? " (cópia local)" : ""}`)));
});
