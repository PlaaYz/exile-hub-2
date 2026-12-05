// Depois do `tauri build` assinado: copia o instalador para release/ com nome sem espaço e escreve o
// latest.json do updater do Tauri (assinatura tirada do .sig). Suba os três arquivos numa release
// v<versão> do PlaaYz/exile-hub-2; o app lê .../releases/latest/download/latest.json.
// Uso: node scripts/release.mjs ["notas da versão"]
import { copyFileSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const cargo = readFileSync(path.join(root, "Cargo.toml"), "utf8");
const version = cargo.match(/\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/)?.[1];
if (!version) throw new Error("versão não achada em [workspace.package] do Cargo.toml");

const src = path.join(root, "target/release/bundle/nsis", `Exile Hub 2_${version}_x64-setup.exe`);
const name = `ExileHub2-Setup-${version}.exe`;
const out = path.join(root, "release");
const dest = path.join(out, name);

mkdirSync(out, { recursive: true });
copyFileSync(src, dest);
const signature = readFileSync(`${src}.sig`, "utf8").trim();
writeFileSync(`${dest}.sig`, signature);
writeFileSync(
  path.join(out, "latest.json"),
  JSON.stringify(
    {
      version,
      notes: process.argv[2] || `Exile Hub 2 ${version}`,
      pub_date: new Date().toISOString(),
      platforms: {
        "windows-x86_64": { signature, url: `https://github.com/PlaaYz/exile-hub-2/releases/download/v${version}/${name}` },
      },
    },
    null,
    2,
  ),
);
console.log(`release/${name} (${(statSync(dest).size / 1048576).toFixed(1)} MB), release/${name}.sig, release/latest.json`);
