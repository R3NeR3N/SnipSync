// 共通の小物（Python 版 gui/widgets/controls.py の button・label・Switch・Segmented・SliderRow・Field と、QMenu つきのボタン）。
// 見た目は styles/app.css（Python 版 theme.qss() を移したもの）。
import { useEffect, useRef, useState, type ReactNode } from "react";

export type ButtonKind = "" | "primary" | "ghost" | "danger";

export function Button(props: {
  kind?: ButtonKind;
  children: ReactNode;
  onClick?: () => void;
  disabled?: boolean;
  title?: string;
  narrow?: boolean;
  className?: string;
}) {
  const { kind = "", narrow, className = "", ...rest } = props;
  return (
    <button
      type="button"
      className={`btn ${kind ? `btn-${kind}` : ""} ${narrow ? "btn-narrow" : ""} ${className}`}
      onClick={rest.onClick}
      disabled={rest.disabled}
      title={rest.title}
    >
      {rest.children}
    </button>
  );
}

/** 横（または縦）に並ぶ選択肢。1 つだけ選べる。選んだものが黄色。 */
export function Segmented<K extends string>(props: {
  options: Record<K, string>;
  value: K;
  onChange: (key: K) => void;
  vertical?: boolean;
  title?: string;
  disabled?: boolean;
}) {
  const keys = Object.keys(props.options) as K[];
  return (
    <div className={`seg ${props.vertical ? "seg-v" : ""}`} role="radiogroup" title={props.title}>
      {keys.map((k) => (
        <button
          key={k}
          type="button"
          role="radio"
          aria-checked={k === props.value}
          className={`seg-btn ${k === props.value ? "on" : ""}`}
          disabled={props.disabled}
          onClick={() => k !== props.value && props.onChange(k)}
        >
          {props.options[k]}
        </button>
      ))}
    </div>
  );
}

/** オン・オフのスイッチ（オンは黄色）。 */
export function Switch(props: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label?: string;
  title?: string;
  disabled?: boolean;
}) {
  return (
    <label className={`switch ${props.disabled ? "disabled" : ""}`} title={props.title}>
      <input
        type="checkbox"
        role="switch"
        checked={props.checked}
        disabled={props.disabled}
        onChange={(e) => props.onChange(e.currentTarget.checked)}
      />
      <span className="track" aria-hidden="true">
        <span className="knob" />
      </span>
      {props.label ? <span className="switch-text">{props.label}</span> : null}
    </label>
  );
}

/** スライダーと、いまの値（文字）。値は範囲を steps 等分した刻み。 */
export function SliderRow(props: {
  lo: number;
  hi: number;
  steps: number;
  value: number;
  format: (v: number) => string;
  onChange: (v: number) => void;
  title?: string;
  disabled?: boolean;
}) {
  const { lo, hi, steps } = props;
  const pos = Math.round(((props.value - lo) / (hi - lo)) * steps);
  return (
    <div className="slider-row" title={props.title}>
      <input
        type="range"
        min={0}
        max={steps}
        step={1}
        value={pos}
        disabled={props.disabled}
        onChange={(e) => props.onChange(lo + ((hi - lo) * Number(e.currentTarget.value)) / steps)}
      />
      <span className="mono slider-value">{props.format(props.value)}</span>
    </div>
  );
}

/** 設定の 1 項目: 見出し・操作部品・補足の 3 段。 */
export function Field(props: { title?: string; caption?: string; tip?: string; children: ReactNode }) {
  return (
    <div className="field" title={props.tip}>
      {props.title ? <div className="field-title">{props.title}</div> : null}
      <div className="field-body">{props.children}</div>
      {props.caption ? <div className="caption">{props.caption}</div> : null}
    </div>
  );
}

export interface MenuItem {
  label: string;
  title?: string;
  onSelect: () => void;
  disabled?: boolean;
}

/** 押すと下に選択肢が出るボタン（Qt の QPushButton.setMenu）。 */
export function MenuButton(props: { label: string; items: MenuItem[]; title?: string; kind?: ButtonKind; disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    <div className="menu-wrap" ref={ref}>
      <button
        type="button"
        className={`btn ${props.kind ? `btn-${props.kind}` : ""} btn-menu`}
        aria-haspopup="menu"
        aria-expanded={open}
        title={props.title}
        disabled={props.disabled}
        onClick={() => setOpen((v) => !v)}
      >
        {props.label}
      </button>
      {open ? (
        <div className="menu" role="menu">
          {props.items.map((it) => (
            <button
              key={it.label}
              type="button"
              role="menuitem"
              className="menu-item"
              title={it.title}
              disabled={it.disabled}
              onClick={() => {
                setOpen(false);
                it.onSelect();
              }}
            >
              {it.label}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
