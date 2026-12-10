import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

// フォントとアイコンは、Python 版と同じファイル（src/snipsync/assets）を使う。写しを作らない。
const assets = fileURLToPath(new URL("../../../src/snipsync/assets", import.meta.url));
const golden = fileURLToPath(new URL("../../golden", import.meta.url));

// Tauri の推奨設定（https://tauri.app/start/frontend/vite/）。React の Fast Refresh は使わない
// （index.html に、その場で書いたスクリプトが入り、厳しい CSP と合わないため。JSX は Vite が tsconfig の設定で変換する）。
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: false,
    fs: { allow: [".", assets, golden] },
    watch: { ignored: ["**/src-tauri/**"] },
  },
  resolve: { alias: { "@assets": assets } },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "chrome105",
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
  test: {
    include: ["src/**/*.test.ts"],
    environment: "node",
  },
});
