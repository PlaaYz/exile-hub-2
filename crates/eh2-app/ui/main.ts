// A janela só mostra estado e chama comandos; toda regra de jogo fica no Rust.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Settings = { log_path: string; character: string; on_top: boolean; no_spoiler: boolean; hotkey: boolean; notify: boolean };
type Zone = { area_id: string; name: string; level: number; steps: string[] };
type ZoneMark = { name: string; level: number; current: boolean; next: boolean; visited: boolean };
type CampaignState = {
  act: number | null; zone: Zone | null; next_zone: Zone | null; character_level: number | null; area_level: number | null; level_gap: number | null;
  location: "zone" | "town" | "hideout" | "elsewhere"; act_zones: ZoneMark[];
  act_bonuses: { id: string; text: string }[]; acts: { act: number; visited: number; total: number }[];
};
type Time = { year: number; month: number; day: number; hour: number; minute: number; second: number };
type MapSession = { area_id: string; name: string | null; area_level: number; tier: number | null; seed: number; started: Time; duration_secs: number; deaths: number };
type MapSummary = { maps: number; total_secs: number; avg_secs: number; deaths: number; fastest: MapSession; slowest: MapSession };
type EndgameState = {
  current: MapSession | null; history: MapSession[]; summary: MapSummary | null; in_map: boolean;
  by_map: { name: string; tier: number | null; runs: number; avg_secs: number; deaths: number }[];
  days: { date: string; maps: number; deaths: number; total_secs: number }[];
};
type BossSession = { boss: string; area_level: number; attempts: number; deaths: number; duration_secs: number };
type BossSummary = { fights: number; attempts: number; deaths: number; total_secs: number; avg_secs: number };
type BossRow = { boss: string; fights: number; attempts: number; deaths: number; avg_secs: number; attempts_by_day: Record<string, number> };
type BossState = { current: BossSession | null; history: BossSession[]; in_arena: boolean; summary: BossSummary | null; per_boss: BossRow[] };
type Profile = { display: string; done: string[]; build: number | null; map_notes: Record<string, { tier: number; mods: string[] }> };
type ProfileView = { profile: Profile; characters: string[]; waystones: string[]; unknown_areas: { id: string; name: string }[] };
type Update = { version: string; notes: string | null };
type Snapshot = {
  app_version: string;
  settings: Settings;
  log_path: string | null;
  update: Update | null;
  update_error: string | null;
  states: { campaign?: CampaignState; endgame?: EndgameState; bosses?: BossState };
  data: { name: string; game_version: string; local: boolean }[];
};
type Item = { slot: string; text: string; head: { rarity: string | { other: string }; name: string | null; base: string } | null };
type Build = {
  class: string; ascendancy: string | null; level: number; main_skill: string | null; notes: string;
  tree_nodes: number[]; game_version: string | null; tree_version: string | null;
  skill_groups: { label: string | null; slot: string | null; enabled: boolean; gems: { name: string; level: number; quality: number; support: boolean; enabled: boolean }[] }[];
  items: Item[];
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
type Kid = Node | string | null;

/** Cria um elemento só com textContent: texto do log, do clipboard e da build nunca vira HTML. */
function h(tag: string, cls = "", ...kids: Kid[]): HTMLElement {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  el.append(...kids.filter((k): k is Node | string => k !== null));
  return el;
}
const table = (head: string[], rows: (string | number)[][]) =>
  h("table", "", h("tr", "", ...head.map((c) => h("th", "", c))), ...rows.map((r) => h("tr", "", ...r.map((c) => h("td", "", String(c))))));
const dur = (s: number) => `${Math.floor(s / 60)}min ${String(s % 60).padStart(2, "0")}s`;
const show = (el: HTMLElement, ...kids: Kid[]) => el.replaceChildren(...kids.filter((k): k is Node | string => k !== null));
const times = (n: number) => `${n} ${n === 1 ? "vez" : "vezes"}`;
const p2 = (n: number) => String(n).padStart(2, "0");
const today = () => { const d = new Date(); return `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`; };
const rarities: Record<string, string> = { normal: "Normal", magic: "Mágico", rare: "Raro", unique: "Único" };
const rarity = (r: string | { other: string }) => (typeof r === "string" ? (rarities[r] ?? r) : r.other);

function button(text: string, click: () => void, cls = ""): HTMLElement {
  const b = h("button", cls, text) as HTMLButtonElement;
  b.type = "button";
  b.addEventListener("click", click);
  return b;
}
function check(text: string, on: boolean, change: (on: boolean) => void): HTMLElement {
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = on;
  box.addEventListener("change", () => change(box.checked));
  return h("label", `linha marca${on ? " feito" : ""}`, box, text);
}
/** Bloco recolhível que continua aberto quando a tela é redesenhada. */
const opened = new Set<string>();
function fold(key: string, title: string, body: HTMLElement): HTMLElement {
  const d = document.createElement("details");
  d.open = opened.has(key);
  d.addEventListener("toggle", () => (d.open ? opened.add(key) : opened.delete(key)));
  d.append(h("summary", "", title), body);
  return d;
}
/** Roda um comando e escreve o resultado (ou o erro) em `msg`. */
async function say(msg: string, run: () => Promise<string>) {
  try {
    $(msg).textContent = await run();
  } catch (e) {
    $(msg).textContent = String(e);
  }
}

// ---------- estado ----------
let settings: Settings = { log_path: "", character: "", on_top: false, no_spoiler: false, hotkey: false, notify: false };
let campaign: CampaignState | null = null;
let endgame: EndgameState | null = null;
let bosses: BossState | null = null;
/** Quando o estado do mapa chegou: o cronômetro na tela conta a partir daí. */
let endgameAt = Date.now();
let view: ProfileView = { profile: { display: "", done: [], build: null, map_notes: {} }, characters: [], waystones: [], unknown_areas: [] };
const done = (key: string) => view.profile.done.includes(key);
const mark = (text: string, key: string) => check(text, done(key), (on) => invoke("toggle_mark", { key, on }));
const mapName = (m: MapSession) => m.name ?? m.area_id;
const liveSecs = () => (endgame?.current ? endgame.current.duration_secs + (endgame.in_map ? Math.floor((Date.now() - endgameAt) / 1000) : 0) : 0);

// ---------- abas ----------
const tabs = [...document.querySelectorAll<HTMLButtonElement>("[role=tab]")];
function openTab(id: string) {
  for (const t of tabs) {
    t.setAttribute("aria-selected", String(t.dataset.tab === id));
    t.tabIndex = t.dataset.tab === id ? 0 : -1;
    $(t.dataset.tab!).hidden = t.dataset.tab !== id;
  }
  localStorage.setItem("aba", id);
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
openTab(tabs.some((t) => t.dataset.tab === localStorage.getItem("aba")) ? localStorage.getItem("aba")! : "campanha");

// ---------- campanha ----------
function renderCampaign() {
  const s = campaign;
  if (!s) return;
  const el = $("campanha");
  if (!s.zone) return show(el, h("h2", "", "Campanha"), h("p", "vazio", "Nenhuma zona da campanha ainda. Entre numa área com o jogo aberto."));
  const zone = s.zone;
  const gap = s.level_gap === null ? "" : ` (${s.level_gap >= 0 ? "+" : ""}${s.level_gap} em relação à área)`;
  const where = { zone: "", town: "Você está na cidade. Última zona: ", hideout: "Você está no hideout. Última zona: ", elsewhere: "Fora da campanha. Última zona: " }[s.location];
  const hide = (title: string, body: HTMLElement) => (settings.no_spoiler ? fold(`${title}|${zone.area_id || zone.name}`, `Mostrar ${title}`, body) : body);
  const act = s.acts.find((a) => a.act === s.act);
  const bar = document.createElement("progress");
  bar.max = act?.total ?? 1;
  bar.value = act?.visited ?? 0;
  show(el,
    h("h2", "", `Ato ${s.act ?? "?"} — ${zone.name}`),
    where ? h("p", "dica", `${where}${zone.name}.`) : null,
    h("p", "", `Nível da área: ${s.area_level ?? zone.level}. Seu nível: ${s.character_level ?? "?"}${gap}.`),
    s.level_gap !== null && s.level_gap < -3 ? h("p", "alerta", `Você está ${-s.level_gap} níveis abaixo da área.`) : null,
    h("div", "card", h("h3", "", "Passos"),
      zone.steps.length ? hide("passos", h("div", "", ...zone.steps.map((t) => mark(t, `${zone.area_id || zone.name}|${t}`)))) : h("p", "vazio", "Sem objetivo conhecido para esta zona.")),
    s.act_bonuses.length
      ? h("div", "card", h("h3", "", `Bônus do ato (${s.act_bonuses.filter((b) => done(`bonus|${s.act}|${b.id}`)).length}/${s.act_bonuses.length} marcados)`),
          hide("bônus", h("div", "", ...s.act_bonuses.map((b) => mark(b.text, `bonus|${s.act}|${b.id}`)))))
      : null,
    s.next_zone ? h("p", "dica", `Próxima zona: ${s.next_zone.name} (nível ${s.next_zone.level})`) : null,
    act ? h("p", "", `${act.visited}/${act.total} zonas do ato visitadas. `, bar) : null,
    h("p", "dica", s.acts.map((a) => `Ato ${a.act}: ${a.visited}/${a.total}`).join(" · ")),
    h("h3", "", "Zonas do ato"),
    h("ul", "zonas", ...s.act_zones.map((z) => h("li", z.current ? "atual" : z.visited ? "visitada" : "",
      `${z.current ? "▶" : z.visited ? "✓" : "·"} ${z.name} (nível ${z.level})${z.current ? " — atual" : z.next ? " — próxima" : z.visited ? " — visitada" : ""}`))),
  );
}

// ---------- endgame ----------
function renderEndgame() {
  const s = endgame;
  if (!s) return;
  const t = s.summary;
  const day = s.days.find((d) => d.date === today());
  const note = s.current ? view.profile.map_notes[`${s.current.area_id}:${s.current.seed}`] : undefined;
  const last = s.history.slice(-20);
  const longest = Math.max(1, ...last.map((m) => m.duration_secs));
  const bars = h("div", "barras", ...last.map((m) => {
    const bar = h("div", m.deaths ? "barra morreu" : "barra");
    bar.style.height = `${Math.max(3, (m.duration_secs / longest) * 100)}%`;
    bar.title = `${mapName(m)}: ${dur(m.duration_secs)}, mortes: ${m.deaths}`;
    return bar;
  }));
  show($("endgame-estado"),
    h("h2", "", "Endgame"),
    s.current
      ? h("div", "card", h("h3", "", `No mapa: ${mapName(s.current)}`),
          h("p", "", `Nível ${s.current.area_level}${s.current.tier ? `, tier ${s.current.tier}` : ""}. Tempo: `, h("span", "cronometro", dur(liveSecs())), `. Mortes: ${s.current.deaths}.`),
          note ? h("p", "dica", `Waystone anotado: tier ${note.tier}${note.tier === s.current.tier ? " (confere com o nível do mapa)" : ""}. ${note.mods.join(" · ")}`) : null)
      : h("p", "vazio", "Fora de mapa."),
    h("p", "destaque", day ? `Hoje: ${day.maps} ${day.maps === 1 ? "mapa" : "mapas"}, mortes: ${day.deaths}, ${dur(day.total_secs)}.` : "Hoje: nenhum mapa."),
    t ? h("div", "card",
      h("h3", "", `Resumo dos últimos ${t.maps} ${t.maps === 1 ? "mapa" : "mapas"} (o app guarda até 100)`),
      h("p", "", `Tempo total ${dur(t.total_secs)}, média ${dur(t.avg_secs)}, mortes: ${t.deaths}.`),
      h("p", "dica", `Mais rápido: ${mapName(t.fastest)} (${dur(t.fastest.duration_secs)}). Mais lento: ${mapName(t.slowest)} (${dur(t.slowest.duration_secs)}).`),
      bars,
      h("p", "dica", "Duração dos últimos 20 mapas; em vermelho, os com morte.")) : null,
    s.by_map.length ? h("h3", "", "Seus mapas") : null,
    s.by_map.length ? table(["Mapa", "Tier", "Vezes", "Média", "Mortes"], s.by_map.map((m) => [m.name, m.tier ?? "—", m.runs, dur(m.avg_secs), m.deaths])) : null,
    h("h3", "", "Histórico"),
    s.history.length ? table(["Mapa", "Nível", "Tier", "Tempo", "Mortes"], s.history.slice().reverse().map((m) => [mapName(m), m.area_level, m.tier ?? "—", dur(m.duration_secs), m.deaths])) : h("p", "vazio", "Nenhum mapa ainda."),
    s.history.length ? button("Exportar CSV", () => say("csv-msg", async () => `Salvo em ${await invoke<string>("export_csv")}`)) : null,
  );
}
setInterval(() => document.querySelectorAll(".cronometro").forEach((el) => (el.textContent = dur(liveSecs()))), 1000);

// ---------- chefes ----------
function renderBosses() {
  const s = bosses;
  if (!s) return;
  const t = s.summary;
  const result = (deaths: number) => (deaths ? `morreu ${times(deaths)}` : "saiu sem morrer");
  show($("bosses"),
    h("h2", "", "Chefes"),
    h("p", "dica", "O log não diz se o chefe morreu: aqui só aparecem entradas, mortes e tempo."),
    s.current
      ? h("div", "card", h("h3", "", s.current.boss), h("p", "", `${s.in_arena ? "Na arena" : "Saiu da arena"}. Entrou ${times(s.current.attempts)}, ${result(s.current.deaths)}. Tempo: ${dur(s.current.duration_secs)}.`))
      : h("p", "vazio", "Fora de arena de pinnacle."),
    t ? h("p", "", `Total do histórico — lutas: ${t.fights}, entradas: ${t.attempts}, mortes: ${t.deaths}, tempo total ${dur(t.total_secs)}, média ${dur(t.avg_secs)}.`) : null,
    s.per_boss.length ? h("h3", "", "Por chefe") : null,
    s.per_boss.length ? table(["Chefe", "Lutas", "Entradas", "Entradas hoje", "Mortes", "Tempo médio"],
      s.per_boss.map((b) => [b.boss, b.fights, b.attempts, b.attempts_by_day[today()] ?? 0, b.deaths, dur(b.avg_secs)])) : null,
    h("h3", "", "Histórico"),
    s.history.length ? table(["Chefe", "Nível", "Entradas", "Na arena", "Tempo"], s.history.slice().reverse().map((b) => [b.boss, b.area_level, b.attempts, result(b.deaths), dur(b.duration_secs)])) : h("p", "vazio", "Nenhuma luta ainda."),
  );
}

// ---------- builds ----------
type Opened = { id: number; build: Build; done_gems: string[] };
type BuildNames = { last: number | null; items: { id: number; name: string }[] };
type Diff = { only_a: string[]; only_b: string[]; items: { slot: string; a: string | null; b: string | null }[] };
/** A build na tela, redesenhada quando o nível ou as marcações mudam. */
let shown: Opened | null = null;

function renderBuild() {
  if (!shown) return show($("build-saida"));
  const { id, build: b, done_gems } = shown;
  const main = b.skill_groups.findIndex((g) => g.enabled && g.gems.some((x) => x.name === b.main_skill));
  const level = campaign?.character_level ?? null;
  const gap = level === null ? null : b.level - level;
  const mine = view.profile.build === id;
  show($("build-saida"),
    h("h2", "", `${b.ascendancy ?? b.class}, nível ${b.level}`),
    button(mine ? `Build de ${view.profile.display || "seu personagem"} ✓ (desfazer)` : `Usar como build de ${view.profile.display || "seu personagem"}`,
      () => invoke("set_character_build", { id: mine ? null : id })),
    gap === null ? null : h("p", "dica", `Seu nível atual: ${level}. ${gap > 0 ? `Faltam ${gap} níveis para o da build.` : gap < 0 ? "Você já passou do nível da build." : "Você está no nível da build."}`),
    b.main_skill ? h("p", "", `Skill principal: ${b.main_skill}`) : null,
    h("p", "dica", `Árvore: ${b.tree_nodes.length} nós alocados${b.tree_version ? ` (árvore ${b.tree_version.replace("_", ".")})` : ""}${b.game_version ? `, jogo ${b.game_version.replace("_", ".")}` : ""}.`),
    h("h3", "", "Gemas (marque as que você já tem no nível e qualidade)"),
    ...b.skill_groups.map((g, i) => h("div", `card${i === main ? " principal" : ""}${g.enabled ? "" : " desligado"}`,
      h("strong", "", `${g.label ?? g.slot ?? "Grupo"}${i === main ? " — principal" : ""}${g.enabled ? "" : " (desligado)"}`),
      ...g.gems.map((x, j) => {
        const key = `${i}-${j}`;
        const text = `${x.name} · nível ${x.level}, qualidade ${x.quality}%${x.support ? (main >= 0 && i !== main ? " (suporte fora do grupo principal)" : " (suporte)") : ""}${x.enabled ? "" : " (desligada)"}`;
        const row = check(text, done_gems.includes(key), async (on) => {
          await invoke("toggle_gem", { id, key, on });
          if (shown?.id !== id) return;
          shown.done_gems = on ? [...shown.done_gems, key] : shown.done_gems.filter((k) => k !== key);
          renderBuild();
        });
        if (x.support) row.classList.add("suporte");
        if (!x.enabled) row.classList.add("desligado");
        return row;
      }))),
    h("h3", "", "Itens"),
    ...b.items.map((i) => {
      const copy = button("Copiar", () => invoke("copy_text", { text: i.text }).then(() => (copy.textContent = "Copiado"), (e) => (copy.textContent = String(e))));
      return h("div", "card", h("strong", "", i.slot), " ", copy,
        i.head ? h("p", "", `${i.head.name ? `${i.head.name} — ` : ""}${i.head.base} (${rarity(i.head.rarity)})`) : null,
        fold(`item|${id}|${i.slot}`, "Texto completo", h("pre", "", i.text)));
    }),
    b.notes.trim() ? h("div", "card", h("h3", "", "Notas"), h("pre", "", b.notes)) : null,
  );
}

async function buildAction(action: () => Promise<Opened | null>) {
  try {
    shown = await action();
    renderBuild();
    await listBuilds();
  } catch (e) {
    shown = null;
    show($("build-saida"), h("p", "erro", String(e)));
  }
}

async function listBuilds() {
  const { items } = await invoke<BuildNames>("builds");
  show($("build-lista"), items.length ? h("h3", "", "Builds guardadas") : null, ...items.map((b) =>
    h("p", "",
      button(`${view.profile.build === b.id ? "★ " : ""}${b.name}`, () => buildAction(() => invoke<Opened>("open_build", { id: b.id })), b.id === shown?.id ? "aberta" : ""),
      " ",
      button("Remover", () => {
        if (confirm(`Remover "${b.name}" das builds guardadas?`)) buildAction(() => invoke("remove_build", { id: b.id }).then(() => null));
      }))),
    items.length ? button("Exportar lista", () => say("export-msg", async () => `Salva em ${await invoke<string>("export_builds")}`)) : null,
  );
  const pick = () => {
    const s = document.createElement("select");
    s.append(...items.map((b) => new Option(b.name, String(b.id))));
    return s;
  };
  if (items.length < 2) return show($("build-comparar"));
  const a = pick(), b = pick(), out = h("div");
  b.selectedIndex = 1;
  show($("build-comparar"), h("h3", "", "Comparar"), h("p", "", a, " com ", b, " ", button("Comparar", async () => {
    try {
      const d = await invoke<Diff>("compare_builds", { a: Number(a.value), b: Number(b.value) });
      show(out, h("div", "card",
        h("p", "", `Gemas só na primeira: ${d.only_a.join("; ") || "nenhuma"}`),
        h("p", "", `Gemas só na segunda: ${d.only_b.join("; ") || "nenhuma"}`),
        d.items.length ? table(["Slot", "Primeira", "Segunda"], d.items.map((i) => [i.slot, i.a ?? "—", i.b ?? "—"])) : h("p", "", "Mesmos itens.")));
    } catch (e) {
      show(out, h("p", "erro", String(e)));
    }
  })), out);
}

$("importar").addEventListener("click", () => {
  show($("build-saida"), h("p", "dica", "Importando..."));
  buildAction(() => invoke<Opened>("import_build", { text: $<HTMLTextAreaElement>("build-texto").value }));
});

// ---------- waystone ----------
type Waystone = { tier: number; rarity: string | { other: string }; name: string | null; item_level: number | null; corrupted: boolean; mods: string[]; prefixes: string[]; suffixes: string[]; stats: Record<string, number | null> };
const statNames: Record<string, string> = {
  revives_available: "Revives", pack_size: "Tamanho dos grupos", magic_monsters: "Monstros mágicos", rare_monsters: "Monstros raros",
  waystone_drop_chance: "Chance de waystone", item_rarity: "Raridade de itens", monster_rarity: "Raridade dos monstros",
  monster_effectiveness: "Eficácia dos monstros", item_quantity: "Quantidade de itens",
};
const list = (title: string, lines: string[]) => (lines.length ? h("div", "", h("strong", "", `${title} (${lines.length})`), h("ul", "", ...lines.map((m) => h("li", "", m)))) : null);

async function readWaystone(text: string) {
  const el = $("waystone-saida");
  try {
    const { waystone: w, area_level } = await invoke<{ waystone: Waystone; area_level: number | null }>("read_waystone", { text });
    const stats = Object.entries(w.stats).filter(([k, v]) => v !== null && k !== "waystone_drop_chance");
    const drop = w.stats.waystone_drop_chance;
    const about = [rarity(w.rarity), w.name, w.item_level === null ? null : `nível do item ${w.item_level}`].filter(Boolean).join(" · ");
    const summary = [`Waystone tier ${w.tier}${w.corrupted ? " (corrompido)" : ""}`, drop == null ? null : `Chance de waystone ${drop}%`, ...stats.map(([k, v]) => `${statNames[k] ?? k} ${v}`), ...w.mods].filter(Boolean).join("\n");
    const sorted = w.prefixes.length + w.suffixes.length > 0;
    const current = endgame?.current;
    const copy = button("Copiar resumo", () => invoke("copy_text", { text: summary }).then(() => (copy.textContent = "Copiado"), (e) => (copy.textContent = String(e))));
    show(el, h("div", "card",
      h("h3", "", `Tier ${w.tier}${area_level === null ? "" : ` → área de nível ${area_level}`}${w.corrupted ? " (corrompido)" : ""}`),
      about ? h("p", "dica", about) : null,
      drop == null ? null : h("p", "destaque", `Chance de waystone: ${drop}%`),
      stats.length ? table(["Atributo", "Valor"], stats.map(([k, v]) => [statNames[k] ?? k, k === "revives_available" ? v! : `${v}%`])) : null,
      h("p", "", `${w.mods.length} ${w.mods.length === 1 ? "mod" : "mods"}`),
      sorted ? list("Prefixos", w.prefixes) : null,
      sorted ? list("Sufixos", w.suffixes) : null,
      sorted ? null : list("Mods", w.mods),
      sorted || !w.mods.length ? null : h("p", "dica", "Para separar prefixo de sufixo, copie com Ctrl+Alt+C."),
      copy, " ",
      current ? button(`Anotar no mapa atual (${mapName(current)})`, () => invoke("set_map_note", { key: `${current.area_id}:${current.seed}`, tier: w.tier, mods: w.mods })) : null,
    ));
  } catch (e) {
    show(el, h("p", "erro", String(e)));
  }
}
function renderWaystones() {
  show($("waystone-lista"), view.waystones.length ? h("h3", "", "Últimos lidos") : null, ...view.waystones.map((text) => {
    const title = text.split("\n").map((l) => l.trim()).find((l) => /\((Tier|Nível) \d+\)/.test(l)) ?? text.split("\n")[0];
    return h("p", "", button(title, () => { $<HTMLTextAreaElement>("waystone-texto").value = text; readWaystone(text); }));
  }));
}
$("ler-waystone").addEventListener("click", () => readWaystone($<HTMLTextAreaElement>("waystone-texto").value));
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
const texts = ["log_path", "character"] as const;
const flags = ["on_top", "no_spoiler", "hotkey", "notify"] as const;
function fillSettings() {
  texts.forEach((k) => (field(k).value = settings[k]));
  flags.forEach((k) => (field(k).checked = settings[k]));
}
/** Manda sempre o objeto inteiro: campo que faltasse voltaria ao padrão. */
async function saveSettings(next: Settings) {
  // o arquivo é gravado antes de o atalho ser registrado, então o erro dele não desfaz o resto
  settings = next;
  try {
    await invoke("save_settings", { settings: next });
    $("config-msg").textContent = "Salvo.";
  } catch (e) {
    $("config-msg").textContent = String(e);
  }
  fillSettings();
  renderCampaign();
  renderCharacters();
}
form.addEventListener("submit", (ev) => {
  ev.preventDefault();
  const next = { ...settings };
  texts.forEach((k) => (next[k] = field(k).value.trim()));
  flags.forEach((k) => (next[k] = field(k).checked));
  saveSettings(next);
});
function renderCharacters() {
  const select = $<HTMLSelectElement>("personagem");
  const names = view.characters.slice();
  if (settings.character && !names.some((n) => n.toLowerCase() === settings.character.toLowerCase())) names.push(settings.character);
  select.replaceChildren(new Option("(todos)", ""), ...names.map((n) => new Option(n, n)));
  select.value = names.find((n) => n.toLowerCase() === settings.character.toLowerCase()) ?? "";
}
$<HTMLSelectElement>("personagem").addEventListener("change", (ev) => saveSettings({ ...settings, character: (ev.target as HTMLSelectElement).value }));
$("compacto").addEventListener("click", () => invoke("toggle_mini").catch((e) => alert(String(e))));
$("bug").addEventListener("click", async () => {
  try {
    const file = await invoke<string>("bug_report");
    alert(`Relatório copiado para a área de transferência e salvo em:\n${file}\n\nNão leva mensagens privadas, nomes de personagem nem o Client.txt.`);
  } catch (e) {
    alert(String(e));
  }
});
const font = $<HTMLSelectElement>("fonte");
font.value = localStorage.getItem("fonte") ?? "14";
const applyFont = () => (document.documentElement.style.fontSize = `${font.value}px`);
font.addEventListener("change", () => { localStorage.setItem("fonte", font.value); applyFont(); });
applyFont();

// ---------- backup ----------
async function listBackups() {
  const names = await invoke<string[]>("list_backups").catch(() => []);
  $<HTMLSelectElement>("backup-lista").replaceChildren(...names.map((n) => new Option(n, n)));
}
const chosen = () => $<HTMLSelectElement>("backup-lista").value;
$("fazer-backup").addEventListener("click", () => say("backup-msg", async () => {
  const file = await invoke<string>("backup");
  await listBackups();
  return `Salvo em ${file}`;
}));
$("abrir-pasta").addEventListener("click", () => say("backup-msg", async () => { await invoke("open_data_dir"); return ""; }));
$("restaurar").addEventListener("click", () => {
  if (!chosen() || !confirm(`Trocar histórico, builds e configurações pelos de "${chosen()}"? O estado atual é guardado antes.`)) return;
  say("backup-msg", async () => {
    const kept = await invoke<string>("restore_backup", { name: chosen() });
    settings = (await invoke<Snapshot>("snapshot")).settings;
    fillSettings();
    await listBackups();
    await buildAction(async () => null);
    return `Restaurado. O estado anterior ficou em ${kept}`;
  });
});
$("importar-builds").addEventListener("click", () => say("backup-msg", async () => {
  const n = await invoke<number>("import_builds", { name: chosen() });
  await listBuilds();
  return `${n} build(s) nova(s).`;
}));

// ---------- diagnóstico ----------
type Diagnostics = { size: number | null; count: number; last: { time: Time; event: { kind: string } } | null; unknown: [string, number][]; errors: string[] };
const kinds: Record<string, string> = { area_generated: "área gerada", area_entered: "entrou numa área", instance_connecting: "conectando à instância", level_up: "subiu de nível", death: "morte" };
let lastSize: number | null = null;
let grew: Date | null = null;
let extra = "";
setInterval(async () => {
  if ($("config").hidden) return;
  const d = await invoke<Diagnostics>("diagnostics").catch(() => null);
  if (!d) return show($("diagnostico"), h("li", "erro", "Não deu para ler o diagnóstico."));
  // o tamanho comparado entre leituras: a data de modificação atrasa no Windows
  if (lastSize !== null && d.size !== null && d.size > lastSize) grew = new Date();
  lastSize = d.size;
  const t = d.last?.time;
  show($("diagnostico"),
    h("li", "", d.size === null ? "Arquivo de log: não encontrado." : `Arquivo de log: ${(d.size / 1048576).toFixed(1)} MB. ${grew ? `Cresceu pela última vez às ${grew.toLocaleTimeString("pt-BR")}.` : "Não cresceu desde que você abriu esta aba."}`),
    h("li", "", t ? `Último evento reconhecido: ${kinds[d.last!.event.kind] ?? d.last!.event.kind}, ${p2(t.day)}/${p2(t.month)} às ${p2(t.hour)}:${p2(t.minute)}:${p2(t.second)}.` : "Nenhum evento reconhecido ainda."),
    h("li", "", `Eventos lidos desde que o app abriu o log: ${d.count} (inclui a sessão do jogo já em andamento).`),
  );
  // só redesenha quando muda, para as listas abertas não fecharem sozinhas
  const now = JSON.stringify([d.unknown, d.errors, view.unknown_areas]);
  if (now === extra) return;
  extra = now;
  show($("diagnostico-extra"),
    h("details", "", h("summary", "", `Mensagens que o app não reconhece (${d.unknown.length}) — ficam só neste PC e podem ter nomes de outros jogadores`),
      h("ul", "", ...d.unknown.slice().reverse().map(([text, n]) => h("li", "", `${n}× ${text}`)))),
    h("details", "", h("summary", "", `Áreas fora dos dados do app (${view.unknown_areas.length})`),
      h("ul", "", ...view.unknown_areas.map((a) => h("li", "", `${a.id} — ${a.name}`)))),
    d.errors.length ? h("details", "", h("summary", "", "Últimos erros do app"), h("ul", "", ...d.errors.map((e) => h("li", "", e)))) : null,
  );
}, 2000);

// ---------- atualização ----------
function showUpdate(u: Update) {
  $("atualizacao-texto").textContent = `Versão ${u.version} disponível.`;
  if (u.notes) $("atualizacao").title = u.notes;
  $("atualizacao").hidden = false;
}
listen<Update>("update://available", (e) => showUpdate(e.payload));
listen<string>("update://error", (e) => ($("update-erro").textContent = e.payload));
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

function renderLog(path: string | null) {
  const aviso = $("aviso");
  aviso.hidden = path !== null;
  aviso.textContent = "Client.txt do Path of Exile 2 não encontrado. Indique o arquivo ou a pasta do jogo nas Configurações.";
  $("log-atual").textContent = path ? `Lendo: ${path}` : "Nenhum log encontrado.";
}

// ---------- modo compacto ----------
const isMini = location.hash === "#mini";
function renderMini() {
  if (!isMini) return;
  const map = endgame?.in_map ? endgame.current : null;
  show($("mini"),
    map
      ? h("div", "", h("h2", "", mapName(map)), h("p", "grande cronometro", dur(liveSecs())), h("p", "", `Mortes: ${map.deaths}`))
      : h("div", "", h("h2", "", campaign?.zone ? `Ato ${campaign.act} — ${campaign.zone.name}` : "Exile Hub 2"),
          campaign?.zone ? h("p", "", `Área ${campaign.area_level ?? campaign.zone.level}, você ${campaign.character_level ?? "?"}`) : null,
          ...(campaign?.zone && !settings.no_spoiler ? campaign.zone.steps.slice(0, 2).map((s) => h("p", "dica", s)) : [])),
  );
}
if (isMini) {
  // escondido, não removido: o resto da tela continua escrevendo nos elementos dele
  document.querySelector("header")!.style.display = "none";
  document.querySelector("main")!.hidden = true;
  $("mini").hidden = false;
}

// ---------- início ----------
function renderProfile(next: ProfileView) {
  const starred = view.profile.build !== next.profile.build;
  view = next;
  if (starred && !isMini) listBuilds();
  renderCharacters();
  renderCampaign();
  renderEndgame();
  renderWaystones();
  if (shown) renderBuild();
}
// o snapshot só preenche o que nenhum evento preencheu: escutar primeiro e não voltar no tempo
const seen = new Set<string>();
const on = <T>(name: string, render: (p: T) => void) => listen<T>(`${name}://state`, (e) => { seen.add(name); render(e.payload); });
const gotCampaign = (s: CampaignState) => {
  const level = campaign?.character_level;
  campaign = s;
  renderCampaign();
  renderMini();
  if (shown && level !== s.character_level) renderBuild();
};
const gotEndgame = (s: EndgameState) => { endgame = s; endgameAt = Date.now(); renderEndgame(); renderMini(); };
const gotBosses = (s: BossState) => { bosses = s; renderBosses(); };
Promise.all([
  on<CampaignState>("campaign", gotCampaign),
  on<EndgameState>("endgame", gotEndgame),
  on<BossState>("bosses", gotBosses),
  on<ProfileView>("profile", renderProfile),
  listen<string | null>("log://status", (e) => renderLog(e.payload)),
]).then(() => invoke<Snapshot>("snapshot")).then(async (s) => {
  if (!isMini) document.title = `Exile Hub 2 ${s.app_version}`;
  settings = s.settings;
  fillSettings();
  renderLog(s.log_path);
  if (s.update) showUpdate(s.update);
  if (s.update_error) $("update-erro").textContent = s.update_error;
  if (s.states.campaign && !seen.has("campaign")) gotCampaign(s.states.campaign);
  if (s.states.endgame && !seen.has("endgame")) gotEndgame(s.states.endgame);
  if (s.states.bosses && !seen.has("bosses")) gotBosses(s.states.bosses);
  if (!seen.has("profile")) renderProfile(await invoke<ProfileView>("profile"));
  show($("dados"), ...s.data.map((d) => h("li", "", `${d.name.replace(".json", "")}: jogo ${d.game_version.replace("poe2_production/tags/", "")}${d.local ? " (cópia local)" : ""}`)));
  if (isMini) return renderMini();
  listBackups();
  // abre com a build do personagem, ou a última vista
  const { last } = await invoke<BuildNames>("builds");
  const id = view.profile.build ?? last;
  if (id === null) listBuilds();
  else buildAction(() => invoke<Opened>("open_build", { id }));
});
