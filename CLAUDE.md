# Exile Hub 2 — como a gente vai trabalhar

Companion app do **Path of Exile 2**. Os contratos ficam no [SPEC.md](SPEC.md): leia ele antes de mexer em qualquer coisa.
Sempre responda ao usuário em **português**.

## Stack
- **Rust** em toda a lógica, num workspace de crates (`crates/eh2-*`).
- **Tauri 2** na janela, no crate `eh2-app`: `src-tauri/` em Rust e `ui/` em HTML/CSS/TS.
- A UI conversa com o Rust só por comandos e eventos do Tauri. Nenhuma regra de jogo fica no frontend.
- Interface em **pt-BR**.
- O `eh2-core` já existe e é a base. Os módulos implementam `eh2_core::Module` e consomem `GameEvent`; nunca leem o Client.txt direto.

## Estrutura
```
crates/
  eh2-core/         contratos, leitor do log, item do clipboard, rate limit (pronto)
  eh2-campaign/     rota dos atos e interlúdios
  eh2-price-check/  API trade2
  eh2-builds/       import do PoB do PoE 2
  eh2-endgame/      Atlas, waystones, tiers
  eh2-bosses/       pinnacles e sessões
  eh2-app/          Tauri 2, liga tudo
data/               rotas, tiers e bosses em JSON com campo `game_version`
```

## Forma de trabalhar (agentes)
- **Orquestrador**: não escreve código de módulo. Divide o trabalho, define os contratos, junta tudo e roda build e testes. É o único que edita o `Cargo.toml` da raiz, o `SPEC.md` e os tipos públicos do `eh2-core`.
- **Um subagente por crate**. Cada um mexe só no próprio crate e nos `data/*.json` dele. Se precisar mudar um contrato, pede pro orquestrador.
- Um módulo pode criar **um pesquisador** quando faltar um fato do jogo. O pesquisador devolve fatos com fonte, não código, e não cria ninguém. Profundidade máxima: orquestrador → módulo → pesquisador.
- Teto de custo por tarefa. Se estourar, o agente para e reporta.
- **Revisor independente** no fim de cada fase. Só lê e roda:
  `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`.
  A fase só avança com tudo verde.
- Fato não confirmado vira teste com `// UNVERIFIED:` e o lugar onde confirmar.
- Commits pequenos, numa branch `eh2/fase-N`.

## Fases
1. eh2-core: resolver as pendências (formato do log no PoE 2, ids de área, rótulos pt-BR)
2. eh2-campaign + eh2-price-check (em paralelo)
3. eh2-builds + eh2-endgame + eh2-bosses (em paralelo)
4. eh2-app (Tauri 2, UI pt-BR)

## Regras do produto
1. Política de ferramentas de terceiros da GGG: uma tecla faz uma ação. Nada de automação de input no jogo e nada de ler a memória do processo.
2. API de trade: `RateGate` em toda requisição e `User-Agent` com nome, versão e contato. Resultado em cache, sem polling.
3. Dados do jogo fora do código, em `data/*.json`. O app baixa dados novos sem precisar de release.
4. Atualização automática pelo updater do Tauri, com assinatura.
5. Botão de relatar bug: junta a versão do app, a versão dos dados e as últimas linhas reconhecidas do log. Nunca manda o Client.txt inteiro nem whispers.
6. Não mexer no Exile Hub do PoE 1 (`F:\exile-hub`), que é outro projeto.

## Fatos do ambiente
- O PoE 2 está instalado neste PC pela Steam em `D:\SteamLibrary\steamapps\common\Path of Exile 2` (log atual em `logs\Client.txt`).
  A pasta do Steam padrão no C: só guarda logs antigos de junho/2026; sem caminho escolhido, o app usa o log mais recente.
- Para conferir formato de log, rode o replay em vez de chutar: `cargo run -p eh2-core --example tail -- --replay`.
- O log deste PC vai só até o ato 3, o cliente está em inglês e não tem whisper. O que falta confirmar está na seção 5 do SPEC.md.
- Nos testes, troque nomes de personagem e IPs reais por `Exile` e `1.2.3.4`.
