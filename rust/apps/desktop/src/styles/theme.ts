// Canvas で描くときの色・書体。tokens.css の CSS 変数を読む（値の正本は tokens.css。二重に書かない）。

export interface Theme {
  bench: string;
  panel: string;
  well: string;
  edge: string;
  raised: string;
  chalk: string;
  dust: string;
  pencil: string;
  cut: string;
  speed: string;
  keep: string;
  cutWave: string;
  keepBar: string;
  cueFill: string[];
  cueFillSelected: string[];
  speakers: string[];
  rControl: number;
  sizeTitle: number;
  sizeBody: number;
  sizeCaption: number;
  fontUi: string;
  fontMono: string;
}

export function readTheme(el: Element = document.documentElement): Theme {
  const css = getComputedStyle(el);
  const v = (name: string) => css.getPropertyValue(name).trim();
  const px = (name: string) => Number.parseFloat(v(name));
  const four = (prefix: string) => [1, 2, 3, 4].map((i) => v(`${prefix}-${i}`));
  return {
    bench: v("--bench"),
    panel: v("--panel"),
    well: v("--well"),
    edge: v("--edge"),
    raised: v("--raised"),
    chalk: v("--chalk"),
    dust: v("--dust"),
    pencil: v("--pencil"),
    cut: v("--cut"),
    speed: v("--speed"),
    keep: v("--keep"),
    cutWave: v("--cut-wave"),
    keepBar: v("--keep-bar"),
    cueFill: four("--cue-fill"),
    cueFillSelected: four("--cue-fill-selected"),
    speakers: four("--speaker"),
    rControl: px("--r-control"),
    sizeTitle: px("--size-title"),
    sizeBody: px("--size-body"),
    sizeCaption: px("--size-caption"),
    fontUi: v("--font-ui"),
    fontMono: v("--font-mono"),
  };
}
