// 進み具合の文言（Python 版 runner.py の _on_progress）と、処理の結果から字幕を取り出す決まり（_start_point）。
import { describe, expect, it } from "vitest";
import type { RunResult } from "../backend/run-commands";
import { progressText, startCues } from "./run";

const cue = (text: string) => ({ start: 0, end: 1, sourceStart: 0, sourceEnd: 1, text, speaker: null });

describe("progressText", () => {
  it("文字起こしは、時刻と割合", () => {
    expect(progressText({ kind: "transcribe", done: 30, total: 120, text: null }, 0)).toEqual({
      text: "文字起こし中: 0:30 / 2:00（25%）",
      frac: 0.25,
    });
  });
  it("モデルの取得は、4 秒の間の速さを出す。大きさが分からなければ、待ちの文言", () => {
    progressText({ kind: "end", done: null, total: null, text: null }, 0);
    progressText({ kind: "model", done: 0, total: 100e6, text: null }, 10);
    expect(progressText({ kind: "model", done: 20e6, total: 100e6, text: null }, 12)).toEqual({
      text: "AI モデルを取得中: 20 / 100 MB（20% ・ 10.0 MB/秒）",
      frac: 0.2,
    });
    expect(progressText({ kind: "model", done: 0, total: 0, text: null }, 13).text).toBe("AI モデルを取得中: 接続しています…");
  });
  it("読み込み・auto-editor の取得は割合なし。終わりは空", () => {
    expect(progressText({ kind: "load", done: 0, total: 0, text: null }, 0)).toEqual({ text: "AI モデルを読み込んでいます…", frac: -1 });
    expect(progressText({ kind: "tool", done: 0, total: null, text: "取得しています" }, 0)).toEqual({ text: "取得しています", frac: -1 });
    expect(progressText({ kind: "end", done: null, total: null, text: null }, 0)).toEqual({ text: "", frac: -1 });
  });
});

describe("startCues", () => {
  const base: RunResult = {
    stem: "a",
    timelinePath: null,
    srtPath: null,
    extraPaths: [],
    pendingPaths: null,
    markersAdded: 0,
    markerEdlPath: null,
    markerCuts: [],
    speakerMarkersPending: false,
    chunks: [[0, 30, 1]],
    chunksTb: 30,
    baseChunks: [],
    cues: [cue("後")],
    baseCues: [],
  };
  it("手動の区間を重ねていなければ、そのままの字幕", () => {
    expect(startCues(base).map((c) => c.text)).toEqual(["後"]);
  });
  it("重ねる前の字幕と区間があれば、そちらから始める", () => {
    const r = { ...base, baseChunks: [[0, 60, 1]] as RunResult["chunks"], baseCues: [cue("前")] };
    expect(startCues(r).map((c) => c.text)).toEqual(["前"]);
  });
});
