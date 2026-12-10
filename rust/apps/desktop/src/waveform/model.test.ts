import { describe, expect, it } from "vitest";
import { GAINS, MIN_VIEW, WaveformModel } from "./model";

function ready(duration = 100, width = 1000): WaveformModel {
  const m = new WaveformModel();
  m.width = width;
  m.height = 300;
  m.setData(new Float32Array(2400).fill(0.5), [[0, 10, "keep"], [10, 12, "cut"], [12, 100, "speed"]], duration);
  return m;
}

describe("波形の表示範囲（Python 版 Waveform と同じ計算）", () => {
  it("読み込んだ直後は全体", () => {
    const m = ready();
    expect(m.view()).toEqual([0, 100]);
    expect(m.zoomed).toBe(false);
  });

  it("拡大しても、カーソルの位置（anchor）の画面上の位置は動かない", () => {
    const m = ready();
    const anchor = 30;
    const before = m.xOf(anchor);
    m.zoomTime(0.5, anchor);
    expect(m.view()[1] - m.view()[0]).toBeCloseTo(50);
    expect(Math.abs(m.xOf(anchor) - before)).toBeLessThanOrEqual(1);
  });

  it("最大まで拡大しても MIN_VIEW 秒より狭くならず、縮小しきると全体に戻る", () => {
    const m = ready();
    for (let i = 0; i < 40; i++) m.zoomTime(0.5, 50);
    expect(m.view()[1] - m.view()[0]).toBeCloseTo(MIN_VIEW);
    for (let i = 0; i < 40; i++) m.zoomTime(2, 50);
    expect(m.zoomed).toBe(false);
  });

  it("移動は端で止まる", () => {
    const m = ready();
    m.zoomTime(0.1, 0);
    m.pan(-50);
    expect(m.view()[0]).toBe(0);
    m.pan(1000);
    expect(m.view()[1]).toBeCloseTo(100);
  });

  it("波形の大きさは GAINS の段階を 1 つずつ動く", () => {
    const m = ready();
    m.zoomGain(1);
    expect(m.gain).toBe(GAINS[GAINS.indexOf(1) + 1]);
    for (let i = 0; i < 20; i++) m.zoomGain(1);
    expect(m.gain).toBe(GAINS.at(-1));
    m.resetGain();
    expect(m.gain).toBe(1);
  });

  it("座標と時刻の行き来・区間の種類", () => {
    const m = ready();
    expect(m.timeAt(500)).toBeCloseTo(50);
    expect(m.kindAt(m.xOf(11))).toBe("cut");
    expect(m.kindAt(m.xOf(50))).toBe("speed");
  });

  it("再生位置の追いかけ: 真ん中を過ぎたら動かし、利用者が動かしたら次の再生まで止める", () => {
    const m = ready();
    m.zoomTime(0.1, 0); // 0〜10 秒を表示（利用者の操作なので、ここで追いかけは止まる）
    m.follow(7);
    expect(m.view()[0]).toBe(0);
    m.resumeFollow(); // 再生を始めた
    m.follow(3);
    expect(m.view()[0]).toBe(0); // 前半にいる間は動かさない
    m.follow(7);
    expect(m.view()[0]).toBeCloseTo(2); // 真ん中に来るように動く
    m.pan(20); // 利用者の操作
    const v = m.view()[0];
    m.follow(40);
    expect(m.view()[0]).toBe(v);
    m.resumeFollow();
    m.follow(40);
    expect(m.view()[0]).toBeCloseTo(35);
  });

  it("拡大したときは、細かい波形があればそれを使う", () => {
    const m = ready(100, 100);
    m.zoomTime(0.1, 0);
    const [a, b] = m.view();
    m.setDetail({ start: a, end: b, values: new Float32Array(100).fill(0.25) });
    const v = m.visiblePeaks(a, b, 100);
    expect(v[50]).toBeCloseTo(0.5); // 0.25 を全体の最大 0.5 で割る
  });

  it("選んだ区間が変わると、操作の欄に知らせる", () => {
    const m = ready();
    let n = 0;
    m.onViewChange = () => n++;
    m.setSelection([1, 2]);
    expect(n).toBe(1);
  });
});
