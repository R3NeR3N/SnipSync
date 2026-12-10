// 再生（いまはスタブ。音声を出す仕組みは、まだつないでいない）。Python 版 gui/playback.py にあたるものを、ここへ入れる。
// いまは、波形を押した位置へ再生位置の線を動かすだけ（押した結果が目に見えるように）。
import { wave } from "../waveform/shared";

/** 再生の速さの段階（Python 版 work_panel.py の RATES）。 */
export const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4, 6, 8, 12, 16] as const;

export const playback = {
  /** 再生できるか（音声を出す仕組みをつないだら true）。 */
  ready: false,
  /** 元の動画の時刻 sec へ動く（Python 版 Playback.seek_source）。 */
  seekSource(sec: number): void {
    wave.resumeFollow();
    wave.setPlayhead(sec);
  },
};
