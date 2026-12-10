// 更新の確認・取得・入れ替えの、Rust 側のコマンド（src-tauri/src/updater_cmd.rs）の呼び口。
// 名前・引数・戻り値は、Rust 側と 1 対 1 で対応する。取得の進み具合は、出来事 update:progress で届く（src/state/updates.ts が受ける）。
import { invoke } from "@tauri-apps/api/core";

/** リリースの説明文（言語ごと。Rust 側で Markdown の記号を外し、長すぎれば切ってある）。 */
export interface UpdateNotes {
  ja: string;
  en: string;
}

/** 見つかった本体の新しい版（Rust の ReleaseView）。 */
export interface ReleaseView {
  version: string;
  notes: UpdateNotes;
  /** 配布物の大きさ（バイト。分からなければ 0）。 */
  size: number;
  /** この場で更新できるか（インストーラーで入れた版だけ）。false なら「ダウンロードのページを開く」。 */
  canInstall: boolean;
}

/** 更新のある AI モデル（Rust の ModelView）。 */
export interface ModelView {
  key: string;
  size: number;
}

/** 確認の結果（Rust の UpdateView。Python 版 Findings）。 */
export interface UpdateView {
  current: string;
  release: ReleaseView | null;
  appError: string;
  models: ModelView[];
  modelsChecked: number;
  modelsFailed: number;
}

/** 取得の結果。cancelled は「停止」で止めたとき。 */
export interface Transfer {
  ok: boolean;
  cancelled: boolean;
  error: string;
}

/** 取得の進み具合（バイト）。終わったら両方 null。total は分からなければ null。 */
export interface UpdateProgress {
  done: number | null;
  total: number | null;
}

export const UPDATE_PROGRESS = "update:progress";

export const updateCommands = {
  autoEnabled: () => invoke<boolean>("update_auto_enabled"),
  setAuto: (on: boolean) => invoke<void>("update_set_auto", { on }),
  /** manual が false（起動時）なら、1 日 1 回まで・オフなら確認せず null。 */
  check: (manual: boolean) => invoke<UpdateView | null>("update_check", { manual }),
  skipVersion: () => invoke<void>("update_skip_version"),
  skipModel: (key: string) => invoke<void>("update_skip_model", { key }),
  download: () => invoke<Transfer>("update_download"),
  discard: () => invoke<void>("update_discard"),
  /** 取得したインストーラーを起動し、この窓を閉じる（入れ終わると新しい版が起動する）。失敗したら Err（窓は閉じない）。 */
  install: () => invoke<void>("update_install"),
  stop: () => invoke<void>("update_stop"),
  model: (key: string) => invoke<Transfer>("update_model", { key }),
  openPage: () => invoke<void>("update_open_page"),
};
