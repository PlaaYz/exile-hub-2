// A janela só mostra estado e chama comandos; toda regra de jogo fica no Rust.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Settings = { log_path: string; character: string; on_top: boolean };
type Zone = { area_id: string; name: string; level: number; steps: string[] };
type ZoneMark = { name: string; level: number; current: boolean; next: boolean; visited: boolean };
type CampaignState = { act: number | null; zone: Zone | null; next_zone: Zone | null; character_level: number | null; area_level: number | null; level_gap: number | null; location: "zone" | "town" | "hideout" | "elsewhere"; act_zones: ZoneMark[] };
type MapSession = { area_id: string; name: string | null; area_level: number; tier: number | null; duration_secs: number; deaths: number };
type MapSummary = { maps: number; total_secs: number; avg_secs: number; deaths: number; fastest: MapSession; slowest: MapSession };
type EndgameState = { current: MapSession | null; history: MapSession[]; summary: MapSummary | null };
type BossSession = { boss: string; area_level: number; attempts: number; deaths: number; duration_secs: number };
type BossSummary = { fights: number; attempts: number; deaths: number; total_secs: number; avg_secs: number };
type BossState = { current: BossSession | null; history: BossSession[]; in_arena: boolean; summary: BossSummary | null };
type Snapshot = {
  app_version: string;
  settings: Settings;
  log_path: string | null;
  update: Update | null;
  states: { campaign?: CampaignState; endgame?: EndgameState; bosses?: BossState };
  data: { name: string; game_version: string; local: boolean }[];
};
type Build = {
  class: string; ascendancy: string | null; level: number; main_skill: string | null; notes: string;
  skill_groups: { label: string | null; slot: string | null; enabled: boolean; gems: { name: string; level: number; quality: number; support: boolean; enabled: boolean }[] }[];
  items: { slot: string; text: string }[];
};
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
    t.tabIndex = t.dataset.tab === id ? 0 : -1;
    $(t.dataset.tab!).hidden = t.dataset.tab !== id;
  }
}
tabs.forEach((t) => t.addEventListener("click", () => openTab(t.dataset.tab!)));
document.querySelector("[role=tablist]")!.addEventListener("keydown", (ev) => {
  const key = (ev as KeyboardEvent).key;
  const i = tabs.indexOf(document.activeElement as HTMLButtonElement);
  const to = ({ ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 } as Record<string, number>)[key];
  if (to === undefined || i < 0) return;
  ev.preventDefault();
  const next = tabs[(to + tabs.length) % tabs.length];
  next.focus();
  openTab(next.dataset.tab!);
});
openTab("campanha");

// ---------- trackers ----------
const times = (n: number) => `${n} ${n === 1 ? "vez" : "vezes"}`;
let characterLevel: number | null = null;
/** A build na tela, redesenhada quando o nível do personagem muda (ela pode abrir antes de o log ser lido). */
let shown: Build | null = null;

function renderCampaign(s: CampaignState) {
  if (characterLevel !== s.character_level) {
    characterLevel = s.character_level;
    if (shown) renderBuild(shown);
  }
  const el = $("campanha");
  if (!s.zone) return show(el, h("h2", "", "Campanha"), h("p", "vazio", "Nenhuma zona da campanha ainda. Entre numa área com o jogo aberto."));
  const gap = s.level_gap === null ? "" : ` (${s.level_gap >= 0 ? "+" : ""}${s.level_gap} em relação à área)`;
  const where = { zone: "", town: "Você está na cidade. Última zona: ", hideout: "Você está no hideout. Última zona: ", elsewhere: "Fora da campanha. Última zona: " }[s.location];
  show(el,
    h("h2", "", `Ato ${s.act ?? "?"} — ${s.zone.name}`),
    where ? h("p", "dica", `${where}${s.zone.name}.`) : null,
    h("p", "", `Nível da área: ${s.area_level ?? s.zone.level}. Seu nível: ${s.character_level ?? "?"}${gap}.`),
    h("div", "card", h("h3", "", "Passos"), s.zone.steps.length ? h("ol", "", ...s.zone.steps.map((p) => h("li", "", p))) : h("p", "vazio", "Sem objetivo conhecido para esta zona.")),
    s.next_zone ? h("p", "dica", `Próxima zona: ${s.next_zone.name} (nível ${s.next_zone.level})`) : null,
    h("h3", "", "Zonas do ato"),
    h("ul", "zonas", ...s.act_zones.map((z) => h("li", z.current ? "atual" : z.visited ? "visitada" : "",
      `${z.current ? "▶" : z.visited ? "✓" : "·"} ${z.name} (nível ${z.level})${z.current ? " — atual" : z.next ? " — próxima" : z.visited ? " — visitada" : ""}`))),
  );
}

const mapName = (m: MapSession) => m.name ?? m.area_id;

function renderEndgame(s: EndgameState) {
  const t = s.summary;
  show($("endgame-estado"),
    h("h2", "", "Endgame"),
    s.current
      ? h("div", "card", h("h3", "", `No mapa: ${mapName(s.current)}`), h("p", "", `Nível ${s.current.area_level}${s.current.tier ? `, tier ${s.current.tier}` : ""}. Tempo: ${dur(s.current.duration_secs)}. Mortes: ${s.current.deaths}.`))
      : h("p", "vazio", "Fora de mapa."),
    t ? h("div", "card",
      h("h3", "", `Resumo dos últimos ${t.maps} ${t.maps === 1 ? "mapa" : "mapas"}`),
      h("p", "", `Tempo total ${dur(t.total_secs)}, média ${dur(t.avg_secs)}, mortes: ${t.deaths}.`),
      h("p", "dica", `Mais rápido: ${mapName(t.fastest)} (${dur(t.fastest.duration_secs)}). Mais lento: ${mapName(t.slowest)} (${dur(t.slowest.duration_secs)}).`)) : null,
    h("h3", "", "Histórico"),
    s.history.length ? table(["Mapa", "Nível", "Tier", "Tempo", "Mortes"], s.history.slice().reverse().map((m) => [mapName(m), m.area_level, m.tier ?? "—", dur(m.duration_secs), m.deaths])) : h("p", "vazio", "Nenhum mapa ainda."),
  );
}

function renderBosses(s: BossState) {
  const t = s.summary;
  show($("bosses"),
    h("h2", "", "Chefes"),
    h("p", "dica", "O log não diz se o chefe morreu: aqui só aparecem entradas, mortes e tempo."),
    s.current
      ? h("div", "card", h("h3", "", s.current.boss), h("p", "", `${s.in_arena ? "Na arena" : "Saiu da arena"}. Entrou ${times(s.current.attempts)}, morreu ${times(s.current.deaths)}. Tempo: ${dur(s.current.duration_secs)}.`))
      : h("p", "vazio", "Fora de arena de pinnacle."),
    t ? h("p", "", `Últimas ${t.fights} lutas: ${t.attempts} entradas, ${t.deaths} mortes, tempo total ${dur(t.total_secs)}, média ${dur(t.avg_secs)}.`) : null,
    h("h3", "", "Histórico"),
    s.history.length ? table(["Chefe", "Nível", "Entradas", "Mortes", "Tempo"], s.history.slice().reverse().map((b) => [b.boss, b.area_level, b.attempts, b.deaths, dur(b.duration_secs)])) : h("p", "vazio", "Nenhuma luta ainda."),
  );
}

function renderLog(path: string | null) {
  const aviso = $("aviso");
  aviso.hidden = path !== null;
  aviso.textContent = "Client.txt do Path of Exile 2 não encontrado. Indique o arquivo ou a pasta do jogo nas Configurações.";
  $("log-atual").textContent = path ? `Lendo: ${path}` : "Nenhum log encontrado.";
}

// ---------- builds ----------
type Opened = { id: number; build: Build };
type Saved = { last: number | null; items: { id: number; name: string }[] };

function renderBuild(b: Build) {
  shown = b;
  const main = b.skill_groups.findIndex((g) => g.enabled && g.gems.some((x) => x.name === b.main_skill));
  const gap = characterLevel === null ? null : b.level - characterLevel;
  show($("build-saida"),
    h("h2", "", `${b.ascendancy ?? b.class}, nível ${b.level}`),
    gap === null ? null : h("p", "dica", `Seu nível atual: ${characterLevel}. ${gap > 0 ? `Faltam ${gap} níveis para o da build.` : gap < 0 ? "Você já passou do nível da build." : "Você está no nível da build."}`),
    b.main_skill ? h("p", "", `Skill principal: ${b.main_skill}`) : null,
    h("h3", "", "Gemas"),
    ...b.skill_groups.map((g, i) => h("div", `card${i === main ? " principal" : ""}${g.enabled ? "" : " desligado"}`,
      h("strong", "", `${g.label ?? g.slot ?? "Grupo"}${i === main ? " — principal" : ""}${g.enabled ? "" : " (desligado)"}`),
      h("ul", "", ...g.gems.map((x) => h("li", `${x.support ? "suporte" : "skill"}${x.enabled ? "" : " desligado"}`,
        `${x.name} · nível ${x.level}, qualidade ${x.quality}%${x.support ? (main >= 0 && i !== main ? " (suporte fora do grupo principal)" : " (suporte)") : ""}${x.enabled ? "" : " (desligada)"}`))))),
    h("h3", "", "Itens"),
    ...b.items.map((i) => {
      const copy = h("button", "", "Copiar");
      copy.addEventListener("click", () => invoke("copy_text", { text: i.text }).then(() => (copy.textContent = "Copiado"), (e) => (copy.textContent = String(e))));
      return h("div", "card", h("strong", "", i.slot), " ", copy, h("pre", "", i.text));
    }),
    b.notes.trim() ? h("div", "card", h("h3", "", "Notas"), h("pre", "", b.notes)) : null,
  );
}

async function buildAction(action: () => Promise<Opened | null>) {
  try {
    const opened = await action();
    if (opened) renderBuild(opened.build);
    else {
      shown = null;
      show($("build-saida"));
    }
    await listBuilds(opened?.id ?? null);
  } catch (e) {
    shown = null;
    show($("build-saida"), h("p", "erro", String(e)));
  }
}

async function listBuilds(open: number | null) {
  const { items } = await invoke<Saved>("builds");
  show($("build-lista"), items.length ? h("h3", "", "Builds guardadas") : null, ...items.map((b) => {
    const pick = h("button", b.id === open ? "aberta" : "", b.name);
    pick.addEventListener("click", () => buildAction(() => invoke<Opened>("open_build", { id: b.id })));
    const del = h("button", "", "Remover");
    del.addEventListener("click", () => {
      if (confirm(`Remover "${b.name}" das builds guardadas?`)) buildAction(() => invoke("remove_build", { id: b.id }).then(() => null));
    });
    return h("p", "", pick, " ", del);
  }));
}

$("importar").addEventListener("click", () => {
  show($("build-saida"), h("p", "dica", "Importando..."));
  buildAction(() => invoke<Opened>("import_build", { text: $<HTMLTextAreaElement>("build-texto").value }));
});
// abre com a última build vista
invoke<Saved>("builds").then((s) => (s.last === null ? listBuilds(null) : buildAction(() => invoke<Opened>("open_build", { id: s.last }))));

// ---------- waystone ----------
type Waystone = { tier: number; rarity: string | { other: string }; name: string | null; item_level: number | null; corrupted: boolean; mods: string[]; stats: Record<string, number | null> };
const rarities: Record<string, string> = { normal: "Normal", magic: "Mágico", rare: "Raro", unique: "Único" };
const statNames: Record<string, string> = {
  revives_available: "Revives", pack_size: "Tamanho dos grupos", magic_monsters: "Monstros mágicos", rare_monsters: "Monstros raros",
  waystone_drop_chance: "Chance de waystone", item_rarity: "Raridade de itens", monster_rarity: "Raridade dos monstros",
  monster_effectiveness: "Eficácia dos monstros", item_quantity: "Quantidade de itens",
};
$("ler-waystone").addEventListener("click", async () => {
  const el = $("waystone-saida");
  try {
    const { waystone: w, area_level } = await invoke<{ waystone: Waystone; area_level: number | null }>("read_waystone", { text: $<HTMLTextAreaElement>("waystone-texto").value });
    const stats = Object.entries(w.stats).filter(([k, v]) => v !== null && k !== "waystone_drop_chance");
    const drop = w.stats.waystone_drop_chance;
    const about = [typeof w.rarity === "string" ? rarities[w.rarity] : w.rarity.other, w.name, w.item_level === null ? null : `nível do item ${w.item_level}`].filter(Boolean).join(" · ");
    show(el, h("div", "card",
      h("h3", "", `Tier ${w.tier}${area_level === null ? "" : ` → área de nível ${area_level}`}${w.corrupted ? " (corrompido)" : ""}`),
      about ? h("p", "dica", about) : null,
      drop === null || drop === undefined ? null : h("p", "destaque", `Chance de waystone: ${drop}%`),
      stats.length ? table(["Atributo", "Valor"], stats.map(([k, v]) => [statNames[k] ?? k, k === "revives_available" ? v! : `${v}%`])) : null,
      w.mods.length ? h("ul", "", ...w.mods.map((m) => h("li", "", m))) : h("p", "vazio", "Sem mods."),
    ));
  } catch (e) {
    show(el, h("p", "erro", String(e)));
  }
});

$("colar-waystone").addEventListener("click", async () => {
  try {
    $<HTMLTextAreaElement>("waystone-texto").value = await invoke<string>("clipboard_text");
    $("ler-waystone").click();
  } catch (e) {
    show($("waystone-saida"), h("p", "erro", String(e)));
  }
});

// ---------- configurações ----------
const form = $<HTMLFormElement>("form-config");
const field = (n: keyof Settings) => form.elements.namedItem(n) as HTMLInputElement;
function fillSettings(s: Settings) {
  field("log_path").value = s.log_path;
  field("character").value = s.character;
  field("on_top").checked = s.on_top;
}
form.addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const s: Settings = { log_path: field("log_path").value.trim(), character: field("character").value.trim(), on_top: field("on_top").checked };
  try {
    await invoke("save_settings", { settings: s });
    $("config-msg").textContent = "Salvo.";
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

// ---------- diagnóstico ----------
type Diagnostics = { size: number | null; count: number; last: { time: Record<string, number>; event: { kind: string } } | null };
const kinds: Record<string, string> = { area_generated: "área gerada", area_entered: "entrou numa área", instance_connecting: "conectando à instância", level_up: "subiu de nível", death: "morte" };
let lastSize: number | null = null;
let grew: Date | null = null;
setInterval(async () => {
  if ($("config").hidden) return;
  const d = await invoke<Diagnostics>("diagnostics").catch(() => null);
  if (!d) return show($("diagnostico"), h("li", "erro", "Não deu para ler o diagnóstico."));
  // o tamanho comparado entre leituras: a data de modificação atrasa no Windows
  if (lastSize !== null && d.size !== null && d.size > lastSize) grew = new Date();
  lastSize = d.size;
  const p = (n: number) => String(n).padStart(2, "0");
  const t = d.last?.time;
  show($("diagnostico"),
    h("li", "", d.size === null ? "Arquivo de log: não encontrado." : `Arquivo de log: ${(d.size / 1048576).toFixed(1)} MB. ${grew ? `Cresceu pela última vez às ${grew.toLocaleTimeString("pt-BR")}.` : "Não cresceu desde que você abriu esta aba."}`),
    h("li", "", t ? `Último evento reconhecido: ${kinds[d.last!.event.kind] ?? d.last!.event.kind}, ${p(t.day)}/${p(t.month)} às ${p(t.hour)}:${p(t.minute)}:${p(t.second)}.` : "Nenhum evento reconhecido ainda."),
    h("li", "", `Eventos lidos desde que o app abriu o log: ${d.count} (inclui a sessão do jogo já em andamento).`),
  );
}, 2000);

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
// o snapshot só preenche o que nenhum evento preencheu: escutar primeiro e não voltar no tempo
const seen = new Set<string>();
const on = <T>(name: string, render: (p: T) => void) => listen<T>(`${name}://state`, (e) => { seen.add(name); render(e.payload); });
Promise.all([
  on<CampaignState>("campaign", renderCampaign),
  on<EndgameState>("endgame", renderEndgame),
  on<BossState>("bosses", renderBosses),
  listen<string | null>("log://status", (e) => renderLog(e.payload)),
]).then(() => invoke<Snapshot>("snapshot")).then((s) => {
  document.title = `Exile Hub 2 ${s.app_version}`;
  fillSettings(s.settings);
  renderLog(s.log_path);
  if (s.update) showUpdate(s.update);
  if (s.states.campaign && !seen.has("campaign")) renderCampaign(s.states.campaign);
  if (s.states.endgame && !seen.has("endgame")) renderEndgame(s.states.endgame);
  if (s.states.bosses && !seen.has("bosses")) renderBosses(s.states.bosses);
  show($("dados"), ...s.data.map((d) => h("li", "", `${d.name.replace(".json", "")}: jogo ${d.game_version.replace("poe2_production/tags/", "")}${d.local ? " (cópia local)" : ""}`)));
});
