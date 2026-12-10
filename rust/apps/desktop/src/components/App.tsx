// 窓全体の配置（Python 版 gui/main_window.py の _build）。
//
//   ┌ 上の帯（Toolbar） ─────────────────────────────────────┐
//   │ ファイル │ 作業（波形）            │ 設定                │
//   │  240px   ├────────────────────────┤  400px（最小 390）   │
//   │ (最小170)│ 字幕の確認・編集        │                     │
//   ├──────────┴────────────────────────┴─────────────────────┤
//   │ ログ（120px。隠すと 0、「ログ」で 160px）                │
//   └ 状態の帯（StatusBar） ─────────────────────────────────┘
//
// 境目（8px）はドラッグで動かせる。作業と字幕の高さの比は 340:430 から始める。
import { useRef } from "react";
import { setLogHeight } from "../state/actions";
import { useApp } from "../state/app";
import { setSplits, usePrefs } from "../state/prefs";
import { FilesPanel } from "./FilesPanel";
import { LogPanel } from "./LogPanel";
import { ReviewPanel } from "./ReviewPanel";
import { SettingsPanel } from "./SettingsPanel";
import { StatusBar } from "./StatusBar";
import { Toolbar } from "./Toolbar";
import { UpdateDialog } from "./UpdateDialog";
import { WorkPanel } from "./WorkPanel";

const FILES_MIN = 170;
const SETTINGS_MIN = 390;
const CENTER_MIN = 360;
const WORK_MIN = 220;
const REVIEW_MIN = 160;
const MAIN_MIN = 380;
const HANDLE = 8;
/** ログの欄を、これより低くドラッグしたら隠す（Qt の QSplitter の「たたむ」と同じ）。 */
const LOG_COLLAPSE = 48;

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi));

/** 境目。begin はドラッグを始めたときに呼ばれ、動いた量（px）を受け取る関数を返す。 */
function Handle(props: { dir: "col" | "row"; begin: () => (delta: number) => void; name: string }) {
  const drag = useRef<{ start: number; move: (d: number) => void } | null>(null);
  const pos = (e: React.PointerEvent) => (props.dir === "col" ? e.clientX : e.clientY);
  return (
    <div
      className={`split-handle split-${props.dir}`}
      data-handle={props.name}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { start: pos(e), move: props.begin() };
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (d) d.move(pos(e) - d.start);
      }}
      onPointerUp={() => {
        drag.current = null;
      }}
    />
  );
}

export function App() {
  const logHeight = useApp((s) => s.logHeight);
  // 仕切りの位置は、閉じても残す（src/state/prefs.ts が window.json へ保存する）
  const { filesW, settingsW, workFr } = usePrefs((p) => p.splits);
  const setFilesW = (w: number) => setSplits({ filesW: w });
  const setSettingsW = (w: number) => setSplits({ settingsW: w });
  const setWorkFr = (fr: [number, number]) => setSplits({ workFr: fr });
  const outerRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLDivElement>(null);
  const workRef = useRef<HTMLDivElement>(null);
  const reviewRef = useRef<HTMLDivElement>(null);

  return (
    <div className="root-frame">
      <Toolbar />
      <div className="outer-split" ref={outerRef}>
        <div className="main-split" ref={mainRef}>
          <FilesPanel style={{ width: filesW }} />
          <Handle
            dir="col"
            name="files"
            begin={() => {
              const w0 = filesW;
              const total = mainRef.current?.clientWidth ?? 0;
              return (d) => setFilesW(clamp(w0 + d, FILES_MIN, total - settingsW - CENTER_MIN - 2 * HANDLE));
            }}
          />
          <div className="center-split">
            <div className="pane" ref={workRef} style={{ flex: `${workFr[0]} 1 0`, minHeight: WORK_MIN }}>
              <WorkPanel />
            </div>
            <Handle
              dir="row"
              name="center"
              begin={() => {
                const h0 = workRef.current?.offsetHeight ?? 0;
                const r0 = reviewRef.current?.offsetHeight ?? 0;
                return (d) => {
                  const a = clamp(h0 + d, WORK_MIN, h0 + r0 - REVIEW_MIN);
                  setWorkFr([a, h0 + r0 - a]);
                };
              }}
            />
            <div className="pane" ref={reviewRef} style={{ flex: `${workFr[1]} 1 0`, minHeight: REVIEW_MIN }}>
              <ReviewPanel />
            </div>
          </div>
          <Handle
            dir="col"
            name="settings"
            begin={() => {
              const s0 = settingsW;
              const total = mainRef.current?.clientWidth ?? 0;
              return (d) => setSettingsW(clamp(s0 - d, SETTINGS_MIN, total - filesW - CENTER_MIN - 2 * HANDLE));
            }}
          />
          <div className="panel settings-frame" style={{ width: settingsW }}>
            <SettingsPanel />
          </div>
        </div>
        <Handle
          dir="row"
          name="log"
          begin={() => {
            const l0 = logHeight;
            const total = outerRef.current?.clientHeight ?? 0;
            return (d) => {
              const h = clamp(l0 - d, 0, total - MAIN_MIN - HANDLE);
              setLogHeight(h < LOG_COLLAPSE ? 0 : h);
            };
          }}
        />
        <LogPanel height={logHeight} />
      </div>
      <StatusBar />
      <UpdateDialog />
    </div>
  );
}
