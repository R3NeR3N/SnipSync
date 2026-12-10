// 窓に 1 つの波形（カットマップ）。描画は Waveform.tsx、操作の欄（拡大・手動区間）は WorkPanel.tsx、ショートカットは
// shortcuts/actions.ts が、同じものを見る。状態は React の外（再生中は毎フレーム変わるため）。
import { useSyncExternalStore } from "react";
import { WaveformModel } from "./model";

export const wave = new WaveformModel();

let version = 0;
const listeners = new Set<() => void>();
wave.onViewChange = () => {
  version++;
  for (const fn of listeners) fn();
};

/** 表示範囲・波形の大きさ・選んだ区間が変わったら描き直す（部品の中で呼ぶ）。返す値は変わった回数。 */
export function useWaveView(): number {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => version,
  );
}
