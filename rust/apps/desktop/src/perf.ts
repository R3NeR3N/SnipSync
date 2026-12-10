// 波形の描画にかかった時間の記録（60fps で描けているかを確かめる。偽物のモードの window.__snipsyncDebug から読む）。
const KEEP = 600;

export const perf = {
  /** 直近の描画（requestAnimationFrame 1 回分）にかかった時間（ミリ秒）。 */
  paintMs: [] as number[],
  /** 下絵（波形そのもの）も描き直した回数と、上に重ねるものだけの回数。 */
  basePaints: 0,
  overlayPaints: 0,
  record(ms: number, base: boolean): void {
    this.paintMs.push(ms);
    if (this.paintMs.length > KEEP) this.paintMs.shift();
    if (base) this.basePaints++;
    else this.overlayPaints++;
  },
  reset(): void {
    this.paintMs = [];
    this.basePaints = 0;
    this.overlayPaints = 0;
  },
};
