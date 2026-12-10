// 画面の入口。Tauri の窓の中なら Rust のコマンドを使い、ブラウザーで開いたとき（Vite の dev サーバー）は偽物のバックエンドを入れる。
import "./styles/fonts.css";
import "./styles/tokens.css";
import "./styles/app.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { inTauri } from "./backend/commands";
import { App } from "./components/App";
import { t } from "./i18n";
import { installShortcuts } from "./shortcuts/dispatch";
import { addPaths, log } from "./state/actions";
import { appStore } from "./state/app";
import { installClose } from "./state/close";
import { installGuards } from "./state/guards";
import { initPrefs, logStartup } from "./state/prefs";
import { installPreview } from "./state/preview";
import { installRunEvents } from "./state/run";
import { installUpdates } from "./state/updates";

async function start(): Promise<void> {
  const mock = !inTauri();
  if (mock) (await import("./backend/mock")).installMock();
  if (mock || import.meta.env.DEV) (await import("./debug")).installDebug();
  await initPrefs(); // 前回の設定・プリセット・言語・仕切り（窓を出す前に）
  await installRunEvents();
  installPreview();
  installGuards();
  if (!mock) await installClose();

  // 窓の題（言語を切り替えたら、題も替える）
  let title = "";
  const syncTitle = () => {
    const next = t(appStore.get().lang, "title");
    if (next === title) return;
    title = next;
    document.title = next;
    void getCurrentWindow().setTitle(next);
  };
  syncTitle();
  appStore.subscribe(syncTitle);

  installShortcuts();
  // 窓へのドロップ（Tauri はファイルのパスを、ドロップの出来事で渡す）。偽物のモードには無い。
  if (!mock) {
    void getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop") void addPaths(e.payload.paths);
    });
  }

  const root = document.getElementById("root");
  if (!root) throw new Error("#root がありません");
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
  log("log_welcome", "muted");
  logStartup();
  await installUpdates(); // 取得の進み具合を受け、2.5 秒後に自動で更新を確認する
}

void start();
