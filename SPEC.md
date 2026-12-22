# Exile Hub 2 — Especificação do núcleo e contratos

Companion app pro **Path of Exile 2**, interface pt-BR. Mesma regra do Exile Hub 1:
lê só **Client.txt**, **clipboard** e **APIs públicas**. Nada de injeção, nada de
escrever na memória do jogo, nada de automatizar input dentro do jogo.

Repositório separado do Exile Hub atual. Nenhum agente toca no projeto do PoE 1.

---

> **0.3.0 (21/12/2026): o price check saiu do app** (crate `eh2-price-check`, `RateGate`, atalho, contato e liga). O que as seções abaixo dizem sobre isso é histórico.

## 1. Estrutura do workspace

```
exile-hub-2/
├── Cargo.toml              # workspace (members listados) — só o orquestrador edita
├── SPEC.md                 # este arquivo — só o orquestrador edita
├── CLAUDE.md             # como a gente trabalha (stack, agentes, regras do produto)
├── data/               # rotas, tiers e bosses em JSON com `game_version` (cada módulo cuida do seu)
└── crates/
    ├── eh2-core/           # FASE 1 — contratos + leitor de log  (pronto)
    ├── eh2-campaign/       # FASE 2 — rota atos + interlúdios  (pronto)
    ├── eh2-price-check/    # FASE 2 — trade2 API  (pronto)
    ├── eh2-builds/         # FASE 3 — import PoB (PoE 2)  (pronto)
    ├── eh2-endgame/        # FASE 3 — Atlas, waystones, tiers  (pronto)
    ├── eh2-bosses/         # FASE 3 — pinnacles + sessões  (pronto)
    └── eh2-app/            # FASE 4 — UI, liga tudo  (pronto)
```

Dependências comuns ficam em `[workspace.dependencies]` (hoje: `serde`, `serde_json`).

## 2. Dono de cada coisa

| Crate / arquivo        | Dono                  | Pode ler        |
|------------------------|-----------------------|-----------------|
| `Cargo.toml`, `SPEC.md`| orquestrador          | todos           |
| `eh2-core`             | agente núcleo         | todos           |
| `eh2-<módulo>`         | agente daquele módulo | todos           |
| testes de integração   | revisor (só leitura + roda testes) | todos |

Mudar um tipo público do `eh2-core` = **mudança de contrato**. Agente de módulo
abre pedido pro orquestrador; não edita o core direto.

## 3. Regras pros agentes

- Profundidade máxima: **orquestrador → módulo → pesquisador**. Pesquisador não cria agente.
- Pesquisador devolve **fatos com fonte** (linha de log real, URL, resposta da API), não código.
- Teto de custo por tarefa definido pelo orquestrador; estourou → para e reporta.
- Commits pequenos numa branch `eh2/fase-N`.
- Cada fase termina com o revisor rodando `cargo test --workspace` + `cargo clippy --workspace --all-targets -- -D warnings`. Verde ou não passa de fase.
- Fato não confirmado vira teste/código marcado com `// UNVERIFIED:` + de onde tirar a confirmação.

---

## 4. Contratos do `eh2-core`

### 4.1 Eventos — `event.rs`

Única fonte de verdade sobre o que aconteceu no jogo. Módulos **nunca** leem Client.txt.

```rust
pub struct LogRecord { pub time: LogTime, pub pid: u32, pub event: GameEvent }
pub struct LogTime { year, month, day, hour, minute, second }  // .seconds(): só para diferenças (relógio local do log)

pub enum GameEvent {
    AreaGenerated { level: u32, area_id: String, seed: u64, area_kind: AreaKind },
    AreaEntered { name: String },
    InstanceConnecting { address: String },
    LevelUp { character: String, class: String, level: u32 },
    Death { character: String },
    Whisper { direction: WhisperDirection, from: String, message: String },
}

pub enum WhisperDirection { From, To }   // `from` = o outro jogador nos dois casos
pub enum AreaKind { Town, Hideout, Campaign { act: u8 }, Map, Unknown }
```

Formato da linha: `AAAA/MM/DD HH:MM:SS <tick> <hash> [NIVEL Client PID] <mensagem>`

Conferido no Client.txt real do PoE 2 (`poe2_production/tags/4.5.0b`, mai–jun/2026, 180 mil linhas);
o replay do leitor bate 1:1 com `grep` nas contagens de cada evento.

| Evento              | Linha real                                                              | Status PoE 2 |
|---------------------|-------------------------------------------------------------------------|--------------|
| `AreaGenerated`     | `Generating level 1 area "G1_1" with seed 434313249`                    | **confirmado** |
| `InstanceConnecting`| `Connecting to instance server at 1.2.3.4:21360 ` (espaço no fim)       | **confirmado** |
| `AreaEntered`       | `[SCENE] Set Source [The Riverbank]`                                    | **confirmado** — PoE 2 **não** escreve `You have entered`. Ignorados: `(null)`, `(unknown)` (loading) e `Act N` (abrir o mapa do mundo) |
| `LevelUp`           | `: Exile (Sorceress) is now level 2`                                    | **confirmado** — depois da ascensão a classe vira a ascendência (`(Stormweaver)`) |
| `Death`             | `: Exile has been slain.`                                               | **confirmado** — vale pra qualquer personagem na área |
| `Whisper`           | `@From <GUILD> Nome: msg` / `@To Nome: msg`                             | **a confirmar** — nenhum whisper no log conferido |

Chat global/trade no PoE 2 sai como `#Nome: msg` (sem `: ` no começo), então chat não falsifica morte/level.

Serializa em JSON com tag `kind` (`{"kind":"area_generated",...,"area_kind":{"kind":"campaign","act":1}}`) — é o formato que vai pra UI.

### 4.2 Leitor de log — `log/`

- `parse_line(&str) -> Option<LogRecord>` — puro, sem IO.
- `LogTailer::open_at_end(path)` — modo normal (Client.txt chega a GBs).
- `LogTailer::open_from_start(path)` — replay de sessão / testes.
- `poll_lines()` / `poll_records()` — segura linha incompleta, reinicia se o arquivo for truncado, reabre a cada poll (não trava o jogo no Windows). Arquivo inexistente = nenhuma linha, não erro.

### 4.3 Barramento — `bus.rs`

```rust
pub trait Module: Send {
    fn id(&self) -> &'static str;          // "campaign", "price_check", ...
    fn on_event(&mut self, record: &LogRecord); // nunca bloqueia
}
```

`EventBus::subscribe()` → `Receiver<Arc<LogRecord>>` (std mpsc); `EventBus::pump(tailer, tick, &stop)`
roda numa thread própria. Tick padrão: `DEFAULT_TICK` = 250 ms. Receiver dropado sai da lista no próximo evento.

### 4.4 Texto de item — `item.rs`

`parse_item_text(&str) -> Option<ItemText>` — só cabeçalho (`item_class`, `rarity`,
`name` (só raro/único), `base`) + `sections` separadas por `--------`. Parse de mods é do `eh2-price-check`.
Aceita cabeçalho em inglês e pt-BR (`Classe do Item:` / `Raridade:`).

### 4.5 Rate limit — `ratelimit.rs`

`RateGate` lê `X-Rate-Limit-Rules`, `X-Rate-Limit-<Regra>`, `X-Rate-Limit-<Regra>-State`
e `Retry-After`. Nada hardcoded — aprende os limites a cada resposta.
**Um `RateGate` por política** (search e fetch são políticas diferentes).
O core não escolhe cliente HTTP: `update(|nome| header, now)` recebe uma busca de header.
Uso: `wait(now)` → se zero, `record_request(now)` → envia → `update(...)`.
Se o servidor contou mais hits que o app (reinício, outro app), o gate conta a diferença como enviada agora.

Endpoints que o price-check vai usar:
- `POST /api/trade2/search/poe2/{league}`
- `GET  /api/trade2/fetch/{ids}?query={id}` (máx. 10 ids por chamada)
- `User-Agent` identificável com contato (exigência da GGG).

### 4.6 Caminhos — `paths.rs`

Ordem: caminho do usuário (pasta do jogo ou o próprio log) → Steam padrão → outras bibliotecas Steam
(`libraryfolders.vdf`) → instalação standalone. Procura `logs/Client.txt` e depois
`logs/LatestClient.txt` dentro de `Path of Exile 2`. `find_client_log(user)` devolve o primeiro que existe.

---

## 5. Pendências

Resolvidas com o log real (jun/2026):
- ~~`AreaEntered`, `LevelUp`, `Death`, `InstanceConnecting`~~ — confirmados (tabela 4.1).
- ~~`LatestClient.txt` no PoE 2~~ — existe (1,1 MB, só a última sessão; o Client.txt tem todas).
- Ids reais vistos: cidades `G1_town`, `G2_town`, `G3_town`; campanha `G<ato>_<n>[_<n>|a]`;
  hideouts `HideoutShoreline`, `HideoutLimestone`, `HideoutFelled`, `HideoutShrine`, `HideoutCanal`, `HideoutVampireManor`;
  liga (hoje `Unknown`): `Abyss_Intro`, `Abyss_Hub`, `IncursionHub`, `IncursionTemplePresent`, `Sanctum_1_Foyer_1`.

Em aberto:
1. Formato do **whisper** no PoE 2 — mandar/receber um whisper e rodar o replay.
2. Ids de **interlúdios** e **mapas/waystones** — o log conferido só vai até o ato 3. Pela fonte (repoe-fork `world_areas.json`
   0.5.5.10) os mapas são `Map*` (155 ids, inclusive torres, únicos e as arenas `MapUberBoss_*`, que ficam com o `eh2-bosses`);
   `BreachDomain_01`, `Delirium_*` e `Expedition*` caem em `Unknown`. Citadels (`MapUberBoss_*Citadel`) são mapas do
   `eh2-endgame`; o resto dos `MapUberBoss_*` (e as variantes `_Quest`) são arenas do `eh2-bosses`. Cidades dos interlúdios:
   `P<n>_Town`. Falta ver tudo isso num log de endgame.
3. Rótulos **pt-BR** de raridade: `Raridade`/`Mágico`/`Raro`/`Único`/`Moeda`/`Gema` batem com o `client_strings` pt do Exiled-Exchange-2 (commit cca3066). Falta só copiar um item no jogo em português, e ver se os sufixos `(implicit)`, `(rune)`... continuam em inglês.
4. Pasta padrão da instalação **standalone** (sem Steam).
5. **Vitória sobre pinnacle**: o log tem falas de chefe (`[INFO Client N] Jamanra, the Abomination: The Maraketh will pay!`),
   mas o core descarta essas linhas. Um evento `NpcDialogue { speaker, text }` só entra no core quando houver fonte para a
   fala de morte de cada pinnacle (log real ou página com as falas). Até lá o `eh2-bosses` devolve `outcome: unknown`.

6. ~~`set_user_agent`~~ e 7. ~~redirecionamentos do `ureq`~~ — resolvidos em 05/12: trocar o contato mantém gates e cache;
   o download de build só segue até 3 redirects para o mesmo esquema e host, e a API da GGG não segue nenhum.
8. ~~Updater e hospedagem de dados~~ — resolvido em 05/12: GitHub Releases no repositório público `PlaaYz/exile-hub-2`
   (ver seção 9, "Atualização"). Falta só provar ao vivo depois da primeira release.

Fonte de verdade: `cargo run -p eh2-core --example tail -- --replay` num PC com o jogo.

### 1.0.0c (conferido em 21/12/2026 num log real)
- Interlúdios (`P*`) saíram do jogo; atos 5 e 6 são `G5_*` e `G6_*`. Vale sobre o que as seções 5 e 7.1 dizem acima.
- Cliente pt-BR: `chegou ao nível` / `chegou no nível`, painel `Ato N`. Linha de morte em pt-BR ainda não vista.
- Whisper `@From` / `@To` confirmado (pendência 1 fechada; guilda não vista).
- Cada `data/*.json` tem `revision`: a cópia local ou baixada só vale se for mais nova que a embutida. Publicou dado novo, some 1.
- Passos dos atos 5 e 6 vêm só do poe2db (zonas sem fonte ficam vazias). Sem fonte para 1.0: recompensas dos atos 1–4 e pinnacles (`bosses.json` continua 4.5.0b).
- Configurações ganhou `character`: com ele preenchido, level up e morte de outros são ignorados. A regra da §9 "game_version diferente" foi trocada por `revision` maior.

---

## 6. Fases

| Fase | Entrega                                  | Agentes em paralelo |
|------|------------------------------------------|---------------------|
| 1    | `eh2-core` + pendências da seção 5       | núcleo (+ pesquisador) |
| 2    | `eh2-campaign`, `eh2-price-check`        | 2                   |
| 3    | `eh2-builds`, `eh2-endgame`, `eh2-bosses`| 3                   |
| 4    | `eh2-app` (UI pt-BR)                     | 1                   |

Revisor no fim de cada fase.

---

## 7. Contratos da fase 2

Regras comuns: nenhum teste acessa a rede; nada de `unwrap` em dado externo (JSON, HTTP, clipboard);
erros são `enum` próprios do crate (sem `anyhow`); tipos que vão pra UI derivam `Serialize`.

### 7.1 `eh2-campaign` — rota dos atos e interlúdios

- Dados em `data/campaign.json`: `{ "game_version": "...", "acts": [ { "act", "name", "zones": [ { "area_id", "name", "level", "steps": [..] } ] } ] }`.
  Cada zona traz o `area_id` do log (`G1_1`), o nome que aparece no `[SCENE] Set Source`, o nível da área e os passos em pt-BR.
  Zona ainda não conferida leva `"verified": false`. `area_id` pode vir vazio quando nenhuma fonte deu o id:
  aí a zona é achada pelo nome da cena (`AreaEntered`). Os interlúdios ficam em `"act": 5` (número escolhido por nós).
- `Route::from_json(&str) -> Result<Route, CampaignError>`; o app passa o texto (embutido ou baixado), o crate não lê arquivo sozinho.
- `CampaignTracker::new(route)` implementa `eh2_core::Module` (id `"campaign"`). Usa `AreaGenerated` (zona e nível da área),
  `AreaEntered` (nome), `LevelUp` (nível do personagem). Cidade e hideout não mudam a zona atual da rota.
- `CampaignTracker::state() -> CampaignState` (`Serialize`): ato, zona atual, passos dela, próxima zona, nível do personagem,
  nível da área e `level_gap` (personagem − área).

### 7.2 `eh2-price-check` — API trade2

- Entrada: `eh2_core::ItemText` (o app lê o clipboard quando o usuário aperta a tecla).
- Mods: casa as linhas de mod do item com os stats da trade (`/api/trade2/data/stats`) por um `StatIndex` carregado de JSON.
  O app baixa e guarda esse JSON; os testes usam uma fixture pequena em `crates/eh2-price-check/tests/fixtures/`.
- `build_query(&ItemText, &StatIndex) -> SearchQuery` — puro, `Serialize` no formato do `POST /api/trade2/search/poe2/{league}`.
- HTTP atrás de um trait `Transport` (o crate traz uma implementação com `ureq`; os testes usam um falso).
  O `UreqTransport` não segue redirecionamento: um 3xx volta como `Response`, e quem chamou decide (o app só segue para o mesmo host).
- `TradeClient::new(transport, user_agent)` + `set_stats(StatIndex)` + `set_user_agent(..)` (troca o contato sem perder gates nem cache) — o `User-Agent` vem do app, com nome, versão e contato. O crate não tem contato fixo.
- Um `RateGate` pra search e outro pra fetch. Se o gate mandar esperar, devolve `PriceError::RateLimited { wait }` na hora:
  nunca dorme, nunca tenta de novo sozinho, nunca faz polling.
- Resultado em cache por (liga, query) com validade; `fetch` em blocos de no máximo 10 ids.
- `price(&mut self, league, &ItemText) -> Result<PriceResult, PriceError>`; `PriceResult` (`Serialize`) traz os preços
  (valor + moeda), o total encontrado e o link da busca no site.

---

## 8. Contratos da fase 3

Mesmas regras comuns da seção 7. Duração = diferença de `LogTime::seconds()`. Nenhum crate lê arquivo ou rede sozinho:
o app passa o texto (JSON de dados, código do PoB, texto do clipboard).

### 8.1 `eh2-builds` — import do PoB do PoE 2

- Entrada: o código de exportação do Path of Building do PoE 2 (base64 url-safe + zlib de um XML) ou o XML direto.
  `decode_code(&str) -> Result<String, BuildError>`; `Build::from_xml(&str) -> Result<Build, BuildError>`.
- Links (pobb.in, pastebin e afins): função pura que devolve a URL do texto cru; quem baixa é o app.
- `Build` (`Serialize`): classe, ascendência, nível, skill principal, grupos de gemas (gema, nível, qualidade,
  suporte ou não, ativo ou não), itens por slot (o texto do item, parseável pelo `eh2_core::parse_item_text`),
  nós da árvore alocados, notas e a versão da árvore/jogo que o PoB gravou.
- Não implementa `Module`.

### 8.2 `eh2-endgame` — Atlas, waystones e tiers

- Dados em `data/endgame.json` (`game_version`): tier do waystone → nível da área, e os mapas conhecidos (id, nome) com `verified`.
- `parse_waystone(&ItemText) -> Option<Waystone>` (`Serialize`): tier, raridade, mods e os números do cabeçalho
  (quantidade e raridade de item, tamanho de pack, ...) quando existirem.
- `MapTracker` implementa `Module` (id `"endgame"`): uma sessão por mapa, de `AreaGenerated` de mapa até a volta pra
  hideout/cidade sem retorno ao mesmo mapa. Guarda área, nível, início, duração e mortes. `state()` traz a sessão atual
  e o histórico (`Serialize`).
- Se descobrir o padrão real dos ids de mapa do PoE 2, pede ao orquestrador a mudança em `AreaKind::classify`.

### 8.3 `eh2-bosses` — pinnacles e sessões

- Dados em `data/bosses.json` (`game_version`): cada pinnacle com nome, `area_id` da arena (ou `verified: false`),
  nível e o que é preciso pra entrar.
- `BossTracker` implementa `Module` (id `"bosses"`): sessão de `AreaGenerated` da arena até sair dela. Guarda o chefe,
  as tentativas (entradas na mesma arena), as mortes e a duração. `state()` traz a sessão atual e o histórico (`Serialize`).
- Matar o chefe só conta se houver linha de log que prove; sem prova o resultado fica `unknown`.

---

## 9. Contratos da fase 4 — `eh2-app`

Tauri 2. Rust em `crates/eh2-app/src-tauri` (pacote `eh2-app`), interface em `crates/eh2-app/ui` (HTML/CSS/TS, Vite).
Toda regra de jogo fica nos crates; a UI só mostra estado e chama comandos.

- **Log**: na inicialização, `paths::find_client_log` (caminho escolhido pelo usuário nas Configurações tem prioridade),
  `LogTailer::open_at_end` e `EventBus::pump` numa thread. Cada módulo (`CampaignTracker`, `MapTracker`, `BossTracker`)
  recebe os eventos e, quando o estado muda, o app emite um evento Tauri com o `state()` serializado
  (`campaign://state`, `endgame://state`, `bosses://state`). Log não encontrado vira aviso na tela, não erro fatal.
- **Dados**: `data/*.json` embutidos no binário (`include_str!`). Se existir uma cópia em `<app_data>/data/<nome>.json`
  e ela carregar sem erro, ela vale. Dados novos vêm do `main` do GitHub (seção 9, "Atualização").
- **Price check**: atalho global configurável (padrão `Ctrl+D`). O usuário copia o item com `Ctrl+C` no jogo e aperta o atalho:
  o app lê o clipboard e chama `TradeClient::price`. **O app nunca simula tecla nem clique** (uma tecla = uma ação, a do usuário).
  Liga escolhida nas Configurações (lista de `/api/trade2/data/leagues`, buscada uma vez por sessão).
  `User-Agent`: `ExileHub2/<versão> (contato: <contato>)`; o contato vem das Configurações e começa vazio —
  sem contato o price check não chama a API e pede para preencher. Nenhum contato fixo no código.
  `/api/trade2/data/stats` é baixado no máximo uma vez por dia e guardado em `<app_data>`.
- **Builds**: colar código ou link; link é baixado pelo app (só os sites do `raw_code_url`), código passa por `decode_code`.
- **Configurações** em `<app_data>/settings.json`: caminho do log, liga, contato, atalho do price check.
- **Relatar bug**: botão que monta um texto com versão do app, `game_version` de cada `data/*.json` e os últimos 50 eventos
  reconhecidos (`LogRecord`), **sem** `Whisper` e sem o Client.txt. Copia para o clipboard e salva em `<app_data>`;
  não envia nada pela rede.
- **Interface** pt-BR, abas: Campanha, Price check, Builds, Endgame, Bosses, Configurações.
- **Lançador**: `abrir.bat` na raiz abre a janela com um duplo clique (compila o que faltar).
- **Atualização**:
  - App: `tauri-plugin-updater` checa uma vez ao abrir
    `https://github.com/PlaaYz/exile-hub-2/releases/latest/download/latest.json` (assinatura minisign; a chave privada fica
    em `%USERPROFILE%\.tauri\exile-hub-2.key`, sem senha, **nunca** no repositório — perdê-la impede atualizar quem já
    instalou). Achou versão nova: evento `update://available`, e o comando `install_update` baixa, instala e reinicia.
  - Dados: `data/*.json` de `https://raw.githubusercontent.com/PlaaYz/exile-hub-2/main/data/<nome>` ao abrir (no máximo
    1x por dia) ou pelo botão "Buscar dados novos" (comando `update_data`, evento `data://updated`). Só grava em
    `<app_data>/data` se o arquivo carregar e a `game_version` for diferente; valem na próxima abertura. Publicar dados
    novos = commit no `main`, sem release.
  - Release: Actions > Build > Run workflow (secret `TAURI_SIGNING_PRIVATE_KEY`, definido com `gh secret set` pelo Git
    Bash) ou local: `tauri build` com a chave no ambiente e `node scripts/release.mjs "notas"`, que deixa em `release/`
    o instalador, o `.sig` e o `latest.json` para subir numa release `v<versão>`. A versão vem de `[workspace.package]`.
- Portão da fase: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` e o build da UI
  (`npm run build` em `crates/eh2-app`, com `tsc --noEmit` sem erro).

## 0.3.1 — revisão colada pelo usuário (2026-12-22)

- Ao abrir, o app relê o log desde o último "LOG FILE OPENING" (últimos 64 MB).
- Jogo reiniciado (pid novo) não conta como tempo de mapa ou chefe; histórico com teto de 100.
- Aba Endgame lê um waystone colado (só texto em inglês).
- Em aberto: linha de morte em pt-BR nunca vista no log; dados de chefes.

## 0.4.0 (2026-12-22)

- `<app_data>/history.json`: progresso e histórico por personagem, com o cursor do último evento contado; `builds.json`: builds importadas (XML).
- Arquivo ilegível é copiado para `*.corrompido` antes de recomeçar.
- Fechar a janela esconde na bandeja; sair é pelo menu do ícone. Posição/tamanho lembrados; "sempre no topo" opcional.
- Waystone: rótulos pt-BR como o Exiled-Exchange-2 os lê; ainda não conferidos com item copiado neste PC.
- Chefes não têm mais "resultado": o log não prova a morte do chefe.
- Em aberto: linha de morte em pt-BR, dados e ids de chefes (bosses.json 4.5.0b), zonas sem objetivo.

## 0.4.1

- Relógio que volta não descarta eventos ao vivo; o cursor guarda o processo do jogo.
- Sem ícone na bandeja, fechar a janela encerra o app.
- builds.json é gravado antes de a lista mudar na memória.

## 0.5.0

- Marcações do usuário (passos, bônus, build do personagem, waystone anotado) ficam em `Store.profiles`, fora do `Saved` dos trackers.
- `campaign.json` revisão 4: `acts[].bonuses`, só com textos lidos no poe2db; o ato 6 não tem fonte.
- Diagnóstico: mensagens de sistema não reconhecidas (só na memória, nunca no relatório de bug) e áreas fora dos dados.
- Backup/restauração em `<app_data>/backups`; erros em `<app_data>/eh2-app.log`.
- Fora do escopo: fala de chefe (sem fonte), assinatura Authenticode, prova do updater ao vivo (só depois de publicar).

## 0.6.0

- Cursor do log por posição: `{file, offset, secs, pid}`. Linhas novas sempre contam; na releitura pula até `offset` se o arquivo é o mesmo, senão por horário (salvos antigos, arquivo trocado).
- `Store.bases`: estado de cada personagem antes da sessão do jogo, usado por "Reprocessar sessão".
- Mudança no que é dos trackers (restaurar, arquivar, juntar histórico, reprocessar) passa por `change_store`: para o log, grava, religa.
- Exportação de histórico tem `kind: exile-hub-2/history`; importar nunca traz cursor.
- "Matei" é marcação do usuário (`Profile.done`), nunca leitura do log.
- Passos: opcional/chefe vêm do começo do texto ("Opcional", "Matar "); o `campaign.json` não mudou de formato.
