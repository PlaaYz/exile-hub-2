# Exile Hub 2 — Especificação do núcleo e contratos

Companion app pro **Path of Exile 2**, interface pt-BR. Mesma regra do Exile Hub 1:
lê só **Client.txt**, **clipboard** e **APIs públicas**. Nada de injeção, nada de
escrever na memória do jogo, nada de automatizar input dentro do jogo.

Repositório separado do Exile Hub atual. Nenhum agente toca no projeto do PoE 1.

---

## 1. Estrutura do workspace

```
exile-hub-2/
├── Cargo.toml              # workspace (members = crates/*) — só o orquestrador edita
├── SPEC.md                 # este arquivo — só o orquestrador edita
├── CLAUDE.md             # como a gente trabalha (stack, agentes, regras do produto)
├── data/               # rotas, tiers e bosses em JSON com `game_version` (cada módulo cuida do seu)
└── crates/
    ├── eh2-core/           # FASE 1 — contratos + leitor de log  (pronto)
    ├── eh2-campaign/       # FASE 2 — rota atos + interlúdios
    ├── eh2-price-check/    # FASE 2 — trade2 API
    ├── eh2-builds/         # FASE 3 — import PoB (PoE 2)
    ├── eh2-endgame/        # FASE 3 — Atlas, waystones, tiers
    ├── eh2-bosses/         # FASE 3 — pinnacles + sessões
    └── eh2-app/            # FASE 4 — UI, liga tudo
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
pub struct LogTime { year, month, day, hour, minute, second }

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
2. Ids de **interlúdios** e **mapas/waystones** — o log conferido só vai até o ato 3. Precisa de um log de endgame.
3. Rótulos **pt-BR** de raridade no clipboard (`Mágico`, `Raro`, `Único`, `Moeda`, `Gema` são palpite) — copiar itens com o cliente em português.
4. Pasta padrão da instalação **standalone** (sem Steam).

Fonte de verdade: `cargo run -p eh2-core --example tail -- --replay` num PC com o jogo.

## 6. Fases

| Fase | Entrega                                  | Agentes em paralelo |
|------|------------------------------------------|---------------------|
| 1    | `eh2-core` + pendências da seção 5       | núcleo (+ pesquisador) |
| 2    | `eh2-campaign`, `eh2-price-check`        | 2                   |
| 3    | `eh2-builds`, `eh2-endgame`, `eh2-bosses`| 3                   |
| 4    | `eh2-app` (UI pt-BR)                     | 1                   |

Revisor no fim de cada fase.
