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
type BossSession = { boss: string; started_at: Time; area_level: number; attempts: number; deaths: number; duration_secs: number };
type BossSummary = { fights: number; attempts: number; deaths: number; total_secs: number; avg_secs: number };
type BossRow = { boss: string; fights: number; attempts: number; deaths: number; avg_secs: number; attempts_by_day: Record<string, number> };
type BossState = { current: BossSession | null; history: BossSession[]; in_arena: boolean; summary: BossSummary | null; per_boss: BossRow[] };
type Profile = { display: string; done: string[]; build: number | null; map_notes: Record<string, { tier: number; mods: string[] }> };
type ProfileView = { profile: Profile; characters: string[]; archived: string[]; waystones: string[]; unknown_areas: { id: string; name: string }[] };
type Update = { version: string; notes: string | null };
type Snapshot = {
  app_version: string;
  settings: Settings;
  log_path: string | null;
  update: Update | null;
  update_error: string | null;
  states: { campaign?: CampaignState; endgame?: EndgameState; bosses?: BossState; hint?: string | null };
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
let view: ProfileView = { profile: { display: "", done: [], build: null, map_notes: {} }, characters: [], archived: [], waystones: [], unknown_areas: [] };
const done = (key: string) => view.profile.done.includes(key);
/** Falha ao gravar: avisa e redesenha, para a marca não ficar na tela sem estar salva. */
const fail = (e: unknown) => { alert(String(e)); renderAll(); };
const run = (command: string, args: Record<string, unknown>) => invoke(command, args).catch(fail);
const mark = (text: string, key: string) => check(text, done(key), (on) => run("toggle_mark", { key, on }));
const mapName = (m: MapSession) => m.name ?? m.area_id;
const since = (at: number, inside: boolean) => (inside ? Math.floor((Date.now() - at) / 1000) : 0);
const liveSecs = () => (endgame?.current ? endgame.current.duration_secs + since(endgameAt, endgame.in_map) : 0);
let bossesAt = Date.now();
const liveBossSecs = () => (bosses?.current ? bosses.current.duration_secs + since(bossesAt, bosses.in_arena) : 0);
/** Diferença do mapa atual para a média das outras vezes no mesmo mapa. */
function versusAverage(): string {
  const map = endgame?.current;
  const row = map && endgame!.by_map.find((r) => r.name === mapName(map));
  if (!map || !row || row.runs < 2 || !row.avg_secs) return "";
  const diff = liveSecs() - row.avg_secs;
  return `${dur(Math.abs(diff))} ${diff > 0 ? "acima" : "abaixo"} da sua média neste mapa (${dur(row.avg_secs)}).`;
}
let hint: string | null = null;
const hintCard = () => hint
  ? h("p", "dica", `${hint} subiu de nível nesta sessão. É o seu personagem? `, button(`Sim, usar ${hint}`, () => saveSettings({ ...settings, character: hint! })))
  : null;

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
openTab(tabs.some((t) => t.dataset.tab === localStorage.getItem("aba")) ? localStorage.getItem("aba")! : "resumo");

// ---------- campanha ----------
const zoneFilter = $<HTMLInputElement>("filtro-zona");
/** O tipo do passo é o que o texto já diz; a marca continua guardada pelo texto inteiro. */
function stepRow(zone: Zone, text: string): HTMLElement {
  const optional = text.startsWith("Opcional");
  const boss = text.startsWith("Matar ");
  const row = mark(text.replace(/^Opcional: /, ""), `${zone.area_id || zone.name}|${text}`);
  if (optional) row.append(h("span", "etiqueta", "opcional"));
  if (boss) row.append(h("span", "etiqueta", "chefe"));
  return row;
}
/** Sem acento e sem maiúscula: "coracao" acha "Coração". */
const plain = (t: string) => t.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
function renderZones() {
  const s = campaign;
  const wanted = plain(zoneFilter.value.trim());
  show($("zonas-ato"), ...(s?.act_zones ?? []).filter((z) => plain(z.name).includes(wanted)).map((z) =>
    h("li", z.current ? "atual" : z.visited ? "visitada" : "",
      `${z.current ? "▶" : z.visited ? "✓" : "·"} ${z.name} (nível ${z.level})${z.current ? " — atual" : z.next ? " — próxima" : z.visited ? " — visitada" : ""}`)));
}
zoneFilter.addEventListener("input", renderZones);
function renderCampaign() {
  const s = campaign;
  if (!s) return;
  const el = $("campanha-estado");
  renderZones();
  if (!s.zone) return show(el, h("h2", "", "Campanha"), hintCard(), h("p", "vazio", "Nenhuma zona da campanha ainda. Entre numa área com o jogo aberto."));
  const zone = s.zone;
  const gap = s.level_gap === null ? "" : ` (${s.level_gap >= 0 ? "+" : ""}${s.level_gap} em relação à área)`;
  const where = { zone: "", town: "Você está na cidade. Última zona: ", hideout: "Você está no hideout. Última zona: ", elsewhere: "Fora da campanha. Última zona: " }[s.location];
  const hide = (title: string, body: HTMLElement) => (settings.no_spoiler ? fold(`${title}|${zone.area_id || zone.name}`, `Mostrar ${title}`, body) : body);
  const act = s.acts.find((a) => a.act === s.act);
  const bar = document.createElement("progress");
  bar.max = act?.total ?? 1;
  bar.value = act?.visited ?? 0;
  const required = zone.steps.filter((t) => !t.startsWith("Opcional"));
  const copy = button("Copiar nome", () => invoke("copy_text", { text: zone.name }).then(() => (copy.textContent = "Copiado"), (e) => (copy.textContent = String(e))));
  show(el,
    h("h2", "", `Ato ${s.act ?? "?"} — ${zone.name} `, copy),
    hintCard(),
    where ? h("p", "dica", `${where}${zone.name}.`) : null,
    h("p", "", `Nível da área: ${s.area_level ?? zone.level}. Seu nível: ${s.character_level ?? "?"}${gap}.`),
    s.level_gap !== null && s.level_gap < -3 ? h("p", "alerta", `Você está ${-s.level_gap} níveis abaixo da área.`) : null,
    h("div", "card", h("h3", "", required.length ? `Passos (feitos: ${required.filter((t) => done(`${zone.area_id || zone.name}|${t}`)).length}/${required.length}, sem contar os marcados como opcionais)` : "Passos"),
      zone.steps.length ? hide("passos", h("div", "", ...zone.steps.map((t) => stepRow(zone, t)))) : h("p", "vazio", "Sem objetivo conhecido para esta zona.")),
    s.act_bonuses.length
      ? h("div", "card", h("h3", "", `Bônus do ato (${s.act_bonuses.filter((b) => done(`bonus|${s.act}|${b.id}`)).length}/${s.act_bonuses.length} marcados)`),
          hide("bônus", h("div", "", ...s.act_bonuses.map((b) => mark(b.text, `bonus|${s.act}|${b.id}`)))))
      : null,
    s.next_zone ? h("p", "dica", `Próxima zona: ${s.next_zone.name} (nível ${s.next_zone.level})`) : null,
    act ? h("p", "", `${act.visited}/${act.total} zonas do ato visitadas. `, bar) : null,
    h("p", "dica", s.acts.map((a) => `Ato ${a.act}: ${a.visited}/${a.total}`).join(" · ")),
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
          h("p", "dica comparacao", versusAverage()),
          note ? h("p", note.tier === s.current.tier ? "dica" : "alerta", `Waystone anotado: tier ${note.tier}. ${s.current.tier === null ? "" : note.tier === s.current.tier ? "Confere com o nível do mapa. " : `Pelo nível do mapa seria tier ${s.current.tier}; mods de área podem mudar o nível. `}${note.mods.join(" · ")}`) : null)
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
    tierCoverage(s),
    h("h3", "", "Histórico"),
    s.history.length ? table(["Mapa", "Nível", "Tier", "Tempo", "Mortes", "Waystone anotado"], s.history.slice().reverse().map((m) => {
      const n = view.profile.map_notes[`${m.area_id}:${m.seed}`];
      return [mapName(m), m.area_level, m.tier ?? "—", dur(m.duration_secs), m.deaths, n ? `T${n.tier}: ${n.mods.join(" · ")}` : ""];
    })) : h("p", "vazio", "Nenhum mapa ainda."),
    s.history.length ? button("Exportar CSV", () => say("csv-msg", async () => `Salvo em ${await invoke<string>("export_csv")}`)) : null,
  );
}
/** Só o nível da área não prova o tier; o que conta é o par waystone anotado × nível do mapa. */
function tierCoverage(s: EndgameState): HTMLElement | null {
  const rows = Array.from({ length: 16 }, (_, i) => i + 1).map((tier) => {
    const maps = s.history.filter((m) => m.tier === tier);
    const notes = maps.map((m) => view.profile.map_notes[`${m.area_id}:${m.seed}`]).filter((n) => n !== undefined);
    return [tier, maps.length, notes.filter((n) => n.tier === tier).length, notes.filter((n) => n.tier !== tier).length];
  });
  if (!rows.some((r) => r[1])) return null;
  return fold("tiers", `Cobertura de tiers (faltam ${rows.filter((r) => !r[1]).length} de 16)`, table(["Tier", "Mapas", "Waystone confere", "Waystone diverge"], rows));
}
setInterval(() => {
  document.querySelectorAll(".cronometro").forEach((el) => (el.textContent = dur(liveSecs())));
  document.querySelectorAll(".cronometro-chefe").forEach((el) => (el.textContent = dur(liveBossSecs())));
  document.querySelectorAll(".comparacao").forEach((el) => (el.textContent = versusAverage()));
}, 1000);
// virou o dia com o app aberto: "hoje" muda sem nenhum evento
let lastDay = today();
setInterval(() => {
  if (today() === lastDay) return;
  lastDay = today();
  renderEndgame();
  renderBosses();
  renderSummary();
}, 30_000);

// ---------- chefes ----------
const killKey = (b: BossSession) => {
  const t = b.started_at;
  return `matei|${b.boss}|${t.year}-${p2(t.month)}-${p2(t.day)} ${p2(t.hour)}:${p2(t.minute)}:${p2(t.second)}`;
};
/** Dias seguidos com entrada, contando do mais recente para trás. */
function streak(days: string[]): number {
  const sorted = days.slice().sort().reverse();
  let n = 0;
  for (const d of sorted) {
    if (n && Date.parse(sorted[n - 1]) - Date.parse(d) !== 86_400_000) break;
    n++;
  }
  return n;
}
/** Entradas até a primeira luta que você marcou como vitória. */
function untilKill(history: BossSession[], boss: string): number | string {
  let entries = 0;
  for (const b of history.filter((x) => x.boss === boss)) {
    entries += b.attempts;
    if (done(killKey(b))) return entries;
  }
  return "—";
}
function renderBosses() {
  const s = bosses;
  if (!s) return;
  const t = s.summary;
  const result = (deaths: number) => (deaths ? `morreu ${times(deaths)}` : "saiu sem morrer");
  show($("bosses"),
    h("h2", "", "Chefes"),
    h("p", "dica", "O log não diz se o chefe morreu: vitória aqui é só a que você marcar."),
    s.current
      ? h("div", "card", h("h3", "", s.current.boss), h("p", "", `${s.in_arena ? "Na arena" : "Saiu da arena"}. Entrou ${times(s.current.attempts)}, ${result(s.current.deaths)}. Tempo: `, h("span", "cronometro-chefe", dur(liveBossSecs())), "."), mark(`Matei ${s.current.boss}`, killKey(s.current)))
      : h("p", "vazio", "Fora de arena de pinnacle."),
    t ? h("p", "", `Total do histórico — lutas: ${t.fights}, entradas: ${t.attempts}, mortes: ${t.deaths}, tempo total ${dur(t.total_secs)}, média ${dur(t.avg_secs)}.`) : null,
    s.per_boss.length ? h("h3", "", "Por chefe") : null,
    s.per_boss.length ? table(["Chefe", "Lutas", "Entradas", "Entradas hoje", "Dias seguidos", "Mortes", "Tempo médio", "Vitórias marcadas", "Entradas até a 1ª"],
      s.per_boss.map((b) => [b.boss, b.fights, b.attempts, b.attempts_by_day[today()] ?? 0, streak(Object.keys(b.attempts_by_day)), b.deaths, dur(b.avg_secs),
        s.history.filter((x) => x.boss === b.boss && done(killKey(x))).length, untilKill(s.history, b.boss)])) : null,
    h("h3", "", "Histórico"),
    s.history.length ? table(["Chefe", "Nível", "Entradas", "Na arena", "Tempo"], s.history.slice().reverse().map((b) => [b.boss, b.area_level, b.attempts, result(b.deaths), dur(b.duration_secs)])) : h("p", "vazio", "Nenhuma luta ainda."),
    s.history.length ? h("h3", "", "Marcar vitórias") : null,
    ...s.history.slice().reverse().map((b) => mark(`Matei ${b.boss} (${p2(b.started_at.day)}/${p2(b.started_at.month)} às ${p2(b.started_at.hour)}:${p2(b.started_at.minute)})`, killKey(b))),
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
      () => run("set_character_build", { id: mine ? null : id })),
    gap === null ? null : h("p", "dica", `Seu nível atual: ${level}. ${gap > 0 ? `Faltam ${gap} níveis para o da build.` : gap < 0 ? "Você já passou do nível da build." : "Você está no nível da build."}`),
    b.main_skill ? h("p", "", `Skill principal: ${b.main_skill}`) : null,
    h("p", "dica", `Árvore: ${b.tree_nodes.length} nós alocados${b.tree_version ? ` (árvore ${b.tree_version.replace("_", ".")})` : ""}${b.game_version ? `, jogo ${b.game_version.replace("_", ".")}` : ""}.`),
    h("p", "", button("Copiar código PoB", () => say("export-msg", async () => {
      await invoke("copy_text", { text: await invoke<string>("build_code", { id }) });
      return "Código copiado.";
    })), " ", button("Exportar esta build", () => say("export-msg", async () => `Salva em ${await invoke<string>("export_build", { id })}`))),
    h("p", "destaque", missing(shown)),
    h("h3", "", "Gemas (marque as que você já tem no nível e qualidade)"),
    ...b.skill_groups.map((g, i) => h("div", `card${i === main ? " principal" : ""}${g.enabled ? "" : " desligado"}`,
      h("strong", "", `${g.label ?? g.slot ?? "Grupo"}${i === main ? " — principal" : ""}${g.enabled ? "" : " (desligado)"}`),
      ...g.gems.map((x, j) => {
        const key = `${i}-${j}`;
        const text = `${x.name} · nível ${x.level}, qualidade ${x.quality}%${x.support ? (main >= 0 && i !== main ? " (suporte fora do grupo principal)" : " (suporte)") : ""}${x.enabled ? "" : " (desligada)"}`;
        const row = check(text, done_gems.includes(key), (on) => markBuild(id, key, on));
        if (x.support) row.classList.add("suporte");
        if (!x.enabled) row.classList.add("desligado");
        return row;
      }))),
    h("h3", "", "Itens"),
    ...b.items.map((i) => {
      const copy = button("Copiar", () => invoke("copy_text", { text: i.text }).then(() => (copy.textContent = "Copiado"), (e) => (copy.textContent = String(e))));
      const key = `item|${i.slot}`;
      return h("div", "card", h("strong", "", i.slot), " ", copy, check("Já tenho", done_gems.includes(key), (on) => markBuild(id, key, on)),
        i.head ? h("p", "", `${i.head.name ? `${i.head.name} — ` : ""}${i.head.base} (${rarity(i.head.rarity)})`) : null,
        fold(`item|${id}|${i.slot}`, "Texto completo", h("pre", "", i.text)));
    }),
    b.notes.trim() ? h("div", "card", h("h3", "", "Notas"), h("pre", "", b.notes)) : null,
  );
}

async function markBuild(id: number, key: string, on: boolean) {
  try {
    await invoke("toggle_gem", { id, key, on });
  } catch (e) {
    return fail(e);
  }
  if (shown?.id !== id) return;
  shown.done_gems = on ? [...shown.done_gems, key] : shown.done_gems.filter((k) => k !== key);
  renderBuild();
}
function missing({ build, done_gems }: Opened): string {
  const gems = build.skill_groups.flatMap((g, i) => (g.enabled ? g.gems.map((x, j) => (x.enabled ? `${i}-${j}` : "")) : [])).filter(Boolean);
  const left = gems.filter((k) => !done_gems.includes(k)).length;
  const items = build.items.filter((i) => !done_gems.includes(`item|${i.slot}`)).length;
  return `Faltam ${left} de ${gems.length} gemas e ${items} de ${build.items.length} itens.`;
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
  buildNames = items;
  renderSummary();
  show($("build-lista"), items.length ? h("h3", "", "Builds guardadas") : null, ...items.map((b) =>
    h("p", "",
      button(`${view.profile.build === b.id ? "★ " : ""}${b.name}`, () => buildAction(() => invoke<Opened>("open_build", { id: b.id })), b.id === shown?.id ? "aberta" : ""),
      " ",
      button("Remover", () => {
        if (!confirm(`Remover "${b.name}" das builds guardadas?`)) return;
        invoke("remove_build", { id: b.id }).then(() => {
          if (shown?.id === b.id) shown = null;
          renderBuild();
          return listBuilds();
        }, fail);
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
      current ? button(`Anotar no mapa atual (${mapName(current)})`, () => run("set_map_note", { key: `${current.area_id}:${current.seed}`, tier: w.tier, mods: w.mods })) : null,
    ));
  } catch (e) {
    show(el, h("p", "erro", String(e)));
  }
}
async function noteWaystone(text: string) {
  const map = endgame?.current;
  if (!map) return alert("Entre num mapa para anotar.");
  try {
    const { waystone: w } = await invoke<{ waystone: Waystone }>("read_waystone", { text });
    await invoke("set_map_note", { key: `${map.area_id}:${map.seed}`, tier: w.tier, mods: w.mods });
  } catch (e) {
    fail(e);
  }
}
function renderWaystones() {
  show($("waystone-lista"), view.waystones.length ? h("h3", "", "Últimos lidos") : null, ...view.waystones.map((text) => {
    const lines = text.split("\n").map((l) => l.trim());
    const tier = text.match(/\((?:Tier|Nível) (\d+)\)/)?.[1];
    const kind = lines.find((l) => /^(Rarity|Raridade):/.test(l))?.split(":")[1].trim();
    const title = [tier ? `Tier ${tier}` : lines[0], kind].filter(Boolean).join(" · ");
    return h("p", "",
      button(title, () => { $<HTMLTextAreaElement>("waystone-texto").value = text; readWaystone(text); }), " ",
      endgame?.current ? button("Anotar no mapa atual", () => noteWaystone(text)) : null);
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
  try {
    // aviso (atalho ocupado) ainda é salvo; erro é nada salvo
    const warning = await invoke<string | null>("save_settings", { settings: next });
    settings = next;
    $("config-msg").textContent = warning ?? "Salvo.";
  } catch (e) {
    $("config-msg").textContent = String(e);
  }
  fillSettings();
  renderAll();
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

$("exportar-historico").addEventListener("click", () => say("backup-msg", async () => {
  const file = await invoke<string>("export_history");
  await listBackups();
  return `Salvo em ${file}`;
}));
$("importar-historico").addEventListener("click", () => say("backup-msg", async () => `${await invoke<number>("import_history", { name: chosen() })} registro(s) novo(s) no personagem atual.`));

// ---------- jornada ----------
$("arquivar").addEventListener("click", () => {
  const name = settings.character;
  if (name && !confirm(`Guardar à parte tudo de ${name} e começar do zero?`)) return;
  say("jornada-msg", async () => `Guardado como ${await invoke<string>("archive_character", { date: today() })}.`);
});
$("reprocessar").addEventListener("click", () => {
  if (!confirm("Contar de novo a sessão do jogo em andamento? Só o que foi jogado com este personagem é recontado.")) return;
  say("jornada-msg", async () => { await invoke("reprocess"); return "Sessão reprocessada."; });
});
function renderArchived() {
  show($("arquivados"), ...view.archived.map((n) => h("p", "", `${n} `, button("Voltar a usar", () => say("jornada-msg", async () => `De volta como ${await invoke<string>("unarchive_character", { title: n, date: today() })}.`)))));
}

// ---------- diagnóstico ----------
type Diagnostics = { size: number | null; count: number; last: { time: Time; event: { kind: string } } | null; unknown: [string, number][]; errors: string[] };
const kinds: Record<string, string> = { area_generated: "área gerada", area_entered: "entrou numa área", instance_connecting: "conectando à instância", level_up: "subiu de nível", death: "morte" };
let lastSize: number | null = null;
let grew: Date | null = null;
let extra = "";
let latest: Diagnostics | null = null;
setInterval(async () => {
  if ($("config").hidden) return;
  const d = await invoke<Diagnostics>("diagnostics").catch(() => null);
  if (!d) return show($("diagnostico"), h("li", "erro", "Não deu para ler o diagnóstico."));
  latest = d;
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

const areasText = () => view.unknown_areas.map((a) => `${a.id} — ${a.name}`).join("\n");
const messagesText = () => (latest?.unknown ?? []).map(([text, n]) => `${n}× ${text}`).join("\n");
function copyDiagnostic(text: string, warn: string) {
  if (!text) return void ($("diagnostico-msg").textContent = "Não há nada para copiar.");
  if (warn && !confirm(warn)) return;
  say("diagnostico-msg", async () => { await invoke("copy_text", { text }); return "Copiado."; });
}
const namesWarning = "As mensagens podem ter nomes de outros jogadores. Confira antes de publicar. Copiar?";
$("copiar-areas").addEventListener("click", () => copyDiagnostic(areasText(), ""));
$("copiar-mensagens").addEventListener("click", () => copyDiagnostic(messagesText(), namesWarning));
$("exportar-diagnostico").addEventListener("click", () => {
  if (!confirm("O arquivo pode ter nomes de outros jogadores. Exportar?")) return;
  const text = `${document.title}\n\nMensagens não reconhecidas:\n${messagesText()}\n\nÁreas desconhecidas:\n${areasText()}\n\nErros:\n${(latest?.errors ?? []).join("\n")}\n`;
  say("diagnostico-msg", async () => `Salvo em ${await invoke<string>("export_diagnostics", { text })}`);
});
$("limpar-erros").addEventListener("click", () => say("diagnostico-msg", async () => { await invoke("clear_errors"); if (latest) latest.errors = []; extra = ""; return "Erros limpos."; }));
$("procurar-atualizacao").addEventListener("click", () => {
  $("atualizacao-msg").textContent = "Procurando…";
  say("atualizacao-msg", () => invoke<string>("check_update_now"));
});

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
  logFound = path !== null;
  renderSummary();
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
  document.body.classList.toggle("morreu", !!map?.deaths);
  const zone = campaign?.zone ?? null;
  const act = campaign?.acts.find((a) => a.act === campaign?.act);
  const bar = document.createElement("progress");
  bar.max = act?.total ?? 1;
  bar.value = act?.visited ?? 0;
  const step = zone && !settings.no_spoiler ? zone.steps.find((t) => !done(`${zone.area_id || zone.name}|${t}`)) : undefined;
  show($("mini"),
    map
      ? h("div", "", h("h2", "", mapName(map)), h("p", "grande cronometro", dur(liveSecs())), h("p", "", `Mortes: ${map.deaths}`))
      : h("div", "", h("h2", "", zone ? `Ato ${campaign!.act} — ${zone.name}` : "Exile Hub 2"),
          endgame?.current ? h("p", "dica", `Em cidade. Último mapa: ${mapName(endgame.current)}.`) : null,
          zone ? h("p", "", `Área ${campaign!.area_level ?? zone.level}, você ${campaign!.character_level ?? "?"} `, act ? bar : null) : null,
          step ? h("p", "dica", step) : null,
          step ? button("Feito", () => run("toggle_mark", { key: `${zone!.area_id || zone!.name}|${step}`, on: true })) : null),
  );
}
if (isMini) {
  // escondido, não removido: o resto da tela continua escrevendo nos elementos dele
  document.querySelector("header")!.style.display = "none";
  document.querySelector("main")!.hidden = true;
  $("mini").hidden = false;
  addEventListener("keydown", (e) => { if (e.key === "Escape") run("toggle_mini", {}); });
}

// ---------- resumo ----------
let logFound = false;
let buildNames: BuildNames["items"] = [];
function renderSummary() {
  if (isMini) return;
  const day = endgame?.days.find((d) => d.date === today());
  const map = endgame?.in_map ? endgame.current : null;
  const todo: [boolean, string, string][] = [
    [logFound, "Achar o log do jogo", "config"],
    [!!settings.character, "Escolher o personagem", "config"],
    [buildNames.length > 0, "Importar uma build", "builds"],
  ];
  const build = buildNames.find((b) => b.id === view.profile.build);
  show($("resumo"),
    h("h2", "", "Resumo"),
    todo.every(([ok]) => ok) ? null : h("div", "card", h("h3", "", "Primeiros passos"),
      ...todo.map(([ok, text, tab]) => h("p", ok ? "dica" : "", `${ok ? "✓" : "○"} ${text} `, ok ? null : button("Abrir", () => openTab(tab))))),
    hintCard(),
    h("p", "destaque", day ? `Hoje: ${day.maps} ${day.maps === 1 ? "mapa" : "mapas"}, mortes: ${day.deaths}, ${dur(day.total_secs)}.` : "Hoje: nenhum mapa."),
    h("p", "", campaign?.zone ? `Campanha: Ato ${campaign.act} — ${campaign.zone.name}, seu nível ${campaign.character_level ?? "?"}.` : "Campanha: nenhuma zona ainda."),
    h("p", "", map ? `No mapa: ${mapName(map)}, ` : "Fora de mapa.", map ? h("span", "cronometro", dur(liveSecs())) : null),
    h("p", "", build ? `Build do personagem: ${build.name}` : "Nenhuma build escolhida para o personagem."),
  );
}
function renderAll() {
  renderCharacters();
  renderCampaign();
  renderEndgame();
  renderBosses();
  renderWaystones();
  renderArchived();
  renderSummary();
  renderMini();
  if (shown) renderBuild();
}

// ---------- início ----------
function renderProfile(next: ProfileView) {
  const starred = view.profile.build !== next.profile.build;
  view = next;
  if (starred && !isMini) listBuilds();
  renderAll();
}
// o snapshot só preenche o que nenhum evento preencheu: escutar primeiro e não voltar no tempo
const seen = new Set<string>();
const on = <T>(name: string, render: (p: T) => void) => listen<T>(`${name}://state`, (e) => { seen.add(name); render(e.payload); });
const gotCampaign = (s: CampaignState) => {
  const level = campaign?.character_level;
  campaign = s;
  renderCampaign();
  renderMini();
  renderSummary();
  if (shown && level !== s.character_level) renderBuild();
};
const gotEndgame = (s: EndgameState) => {
  const entered = s.current?.seed !== endgame?.current?.seed;
  endgame = s;
  endgameAt = Date.now();
  renderEndgame();
  renderMini();
  renderSummary();
  if (entered) renderWaystones();
};
const gotBosses = (s: BossState) => { bosses = s; bossesAt = Date.now(); renderBosses(); };
Promise.all([
  on<CampaignState>("campaign", gotCampaign),
  on<EndgameState>("endgame", gotEndgame),
  on<BossState>("bosses", gotBosses),
  on<ProfileView>("profile", renderProfile),
  listen<string | null>("log://status", (e) => renderLog(e.payload)),
  listen<string | null>("hint://state", (e) => { hint = e.payload; renderCampaign(); renderSummary(); }),
  listen<Settings>("settings://state", (e) => { settings = e.payload; fillSettings(); renderAll(); }),
]).then(() => invoke<Snapshot>("snapshot")).then(async (s) => {
  if (!isMini) document.title = `Exile Hub 2 ${s.app_version}`;
  settings = s.settings;
  hint = s.states.hint ?? null;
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
  renderSummary();
  // abre com a build do personagem, ou a última vista
  const { last } = await invoke<BuildNames>("builds");
  const id = view.profile.build ?? last;
  if (id === null) listBuilds();
  else buildAction(() => invoke<Opened>("open_build", { id }));
});
