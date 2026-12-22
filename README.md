# Exile Hub 2

App de companhia para o **Path of Exile 2** no Windows, em português. Ele só lê o `Client.txt` do jogo e o que você cola nele:
não automatiza teclas, não lê a memória do jogo e não consulta a API de trade.

## O que faz

- **Campanha:** zona atual, passos conhecidos, zonas do ato já visitadas e a próxima.
- **Builds:** importa um código ou link do Path of Building 2 e guarda as builds.
- **Endgame e Chefes:** histórico de mapas e lutas, com tempo, mortes e resumo. Leitor de waystone.
- **Companhia:** fica na bandeja, lembra a janela e pode ficar sempre no topo.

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
