import { defineConfig } from "vite";

export default defineConfig({
  root: "ui",
  clearScreen: false,
  build: { outDir: "../dist", emptyOutDir: true, target: "es2022" },
  server: { port: 5174, strictPort: true },
});
