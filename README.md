# Exile Hub 2

App de companhia para o **Path of Exile 2** no Windows, em português. Ele só lê o `Client.txt` do jogo e o que você cola nele:
não automatiza teclas, não lê a memória do jogo e não consulta a API de trade.

## O que faz

- **Resumo:** o dia, a zona atual, o mapa e a build do personagem, com os primeiros passos para configurar.
- **Campanha:** zona atual, passos e bônus do ato para marcar, progresso por ato e a próxima zona.
- **Builds:** importa um código ou link do Path of Building 2, guarda, compara e marca as gemas prontas.
- **Endgame e Chefes:** histórico de mapas e lutas, resumo por dia, mapa e chefe, cobertura de tiers, exportação em CSV e JSON e leitor de waystone.
- **Companhia:** fica na bandeja, tem modo compacto, atalhos Ctrl+Shift+H e Ctrl+Shift+M e aviso de zona nova opcionais, backup, arquivar jornada, reprocessar a sessão e diagnóstico.

Alguns dados ainda são incompletos: chefes, objetivos de várias zonas e a linha de morte do cliente em português.

## Instalar

Baixe o instalador na página de [releases](https://github.com/PlaaYz/exile-hub-2/releases/latest). O app avisa quando houver versão nova.

## Compilar

Precisa de Rust, Node e do WebView2.

```powershell
cd crates/eh2-app
npm ci
npm run tauri build
```

Testes: `cargo test --workspace`.
