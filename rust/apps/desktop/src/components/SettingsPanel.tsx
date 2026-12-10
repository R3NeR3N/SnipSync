// 右の設定の欄（Python 版 gui/settings_panel.py の SettingsPanel）:
//   プリセット / カット・字幕・書き出し のタブ / 各項目（見出し・操作部品・補足の 3 段）
// 値は appStore の settings（Python 版 Settings と同じ名前・既定値）。変えるときは prefs.changeSetting を通す（使えない値は直す）。
// 組み合わせで使えない項目は、Python 版 sync と同じ決まりで押せなくする（state/settings.ts の enabledFields）。
import { useState } from "react";
import { runCommands } from "../backend/run-commands";
import { useT } from "../i18n/useT";
import { log, setSettingsTab } from "../state/actions";
import { appStore, useApp, type Settings, type SettingsTab } from "../state/app";
import { applyPreset, changeSetting, deletePreset, savePreset, usePrefs } from "../state/prefs";
import { enabledFields, formatG, LANGUAGES, SPEAKER_COUNTS, type Caps } from "../state/settings";
import { toFixedHalfEven } from "../util/py";
import { Button, Field, Segmented, SliderRow, Switch } from "./controls";
import { PromptDialog } from "./settings/PromptDialog";

type Props = { s: Settings; caps: Caps };

/** 文字の欄の確定（Qt の editingFinished: Enter か、ほかへ移ったとき）。 */
function commitOnEnter(e: React.KeyboardEvent<HTMLInputElement>): void {
  if (e.key === "Enter" && !e.nativeEvent.isComposing) e.currentTarget.blur();
}

function CutTab({ s, caps }: Props) {
  const tr = useT();
  const on = enabledFields(s, caps);
  return (
    <>
      <Field title={tr("f_method")} caption={tr("cap_method")} tip={tr("tip_method")}>
        <Segmented
          options={tr.options("method_options") as Record<Settings["cut_mode"], string>}
          value={s.cut_mode}
          onChange={(v) => changeSetting("cut_mode", v)}
        />
      </Field>
      <Field title={tr("f_silence")} caption={tr("cap_silence")} tip={tr("tip_silence")}>
        <div className="row gap6">
          <Segmented
            options={tr.options("silence_options") as Record<Settings["silence"], string>}
            value={s.silence}
            onChange={(v) => changeSetting("silence", v)}
          />
          <span style={{ color: s.silence === "cut" ? "var(--dust)" : "var(--chalk)" }}>{tr("speed_prefix")}</span>
          <input
            key={s.speed}
            className="speed-entry"
            disabled={!on.speed}
            defaultValue={formatG(s.speed)}
            onKeyDown={commitOnEnter}
            onBlur={(e) => {
              changeSetting("speed", e.currentTarget.value); // 数でなければ、いまの値のまま
              e.currentTarget.value = formatG(appStore.get().settings.speed);
            }}
          />
        </div>
      </Field>
      <Field title={tr("f_threshold")} caption={tr("cap_threshold")} tip={tr("tip_threshold")}>
        <SliderRow
          lo={0}
          hi={50}
          steps={100}
          value={s.threshold}
          disabled={!on.threshold}
          format={(v) => `${toFixedHalfEven(v, 1)} ${tr("unit_pct")}`}
          onChange={(v) => changeSetting("threshold", Number(toFixedHalfEven(v, 1)))}
        />
      </Field>
      <Field title={tr("f_margin")} caption={tr("cap_margin")} tip={tr("tip_margin")}>
        <SliderRow
          lo={0}
          hi={2}
          steps={40}
          value={s.margin}
          format={(v) => `${toFixedHalfEven(v, 2)} ${tr("unit_sec")}`}
          onChange={(v) => changeSetting("margin", Number(toFixedHalfEven(v, 2)))}
        />
      </Field>
    </>
  );
}

function SubsTab({ s, caps }: Props) {
  const tr = useT();
  const on = enabledFields(s, caps);
  const langNames = tr.options("language_names");
  return (
    <>
      <Field tip={tr("tip_srt")}>
        <Switch checked={s.srt} disabled={!on.srt} onChange={(v) => changeSetting("srt", v)} label={tr("f_srt")} />
      </Field>
      <Field title={tr("f_model")} caption={tr("cap_model")} tip={tr("tip_model")}>
        <div className="row gap6">
          <select className="stretch" value={s.model} disabled={!on.subs} onChange={(e) => changeSetting("model", e.currentTarget.value)}>
            {Object.entries(tr.options("model_options")).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
          <Button title={tr("tip_model_folder")} onClick={() => void runCommands.openModelFolder(s.model)}>
            {tr("btn_model_folder")}
          </Button>
        </div>
      </Field>
      <Field title={tr("f_language")} caption={tr("cap_language")} tip={tr("tip_language")}>
        <select value={s.language} disabled={!on.language} onChange={(e) => changeSetting("language", e.currentTarget.value)}>
          {LANGUAGES.map((k) => (
            <option key={k} value={k}>
              {k === "auto" ? tr("language_auto") : langNames[k]}
            </option>
          ))}
        </select>
      </Field>
      <Field caption={tr("cap_multilingual")} tip={tr("tip_multilingual")}>
        <Switch
          checked={s.multilingual}
          disabled={!on.multilingual}
          onChange={(v) => changeSetting("multilingual", v)}
          label={tr("f_multilingual")}
        />
      </Field>
      {/* Rust 版は CPU だけで文字起こしする（GPU の部品をまだ移していない）ので、補足は「GPU が見つかりません」 */}
      <Field caption={tr("gpu_cap_none")} tip={tr("tip_gpu")}>
        <div className="row gap6">
          <Switch checked={s.gpu} disabled={!on.gpu} onChange={(v) => changeSetting("gpu", v)} label={tr("f_gpu")} />
          <Button kind="ghost" title={tr("tip_gpu_folder")} onClick={() => void runCommands.openGpuFolder()}>
            {tr("btn_gpu_folder")}
          </Button>
        </div>
      </Field>
      <Field title={tr("f_glossary")} tip={tr("tip_glossary")}>
        <input
          key={s.hotwords}
          className="wide-entry"
          placeholder={tr("glossary_hint")}
          disabled={!on.subs}
          defaultValue={s.hotwords}
          onKeyDown={commitOnEnter}
          onBlur={(e) => changeSetting("hotwords", e.currentTarget.value)}
        />
      </Field>
      <Field caption={tr("cap_review")} tip={tr("tip_review")}>
        <Switch checked={s.review} disabled={!on.subs} onChange={(v) => changeSetting("review", v)} label={tr("f_review")} />
      </Field>
      <Field caption={tr("cap_snap")} tip={tr("tip_snap")}>
        <Switch checked={s.snap_srt} disabled={!on.subs} onChange={(v) => changeSetting("snap_srt", v)} label={tr("f_snap")} />
      </Field>
      <Field title={tr("f_chars")} caption={tr("cap_chars")} tip={tr("tip_chars")}>
        <SliderRow
          lo={0}
          hi={40}
          steps={40}
          value={s.line_chars}
          disabled={!on.subs}
          format={(v) => (Math.trunc(v) === 0 ? tr("chars_off") : `${Math.trunc(v)} ${tr("unit_chars")}`)}
          onChange={(v) => changeSetting("line_chars", Math.trunc(v))}
        />
      </Field>
      <Field caption={tr("cap_speakers")} tip={tr("tip_speakers")}>
        <div className="row gap6">
          <Switch checked={s.diarize} disabled={!on.diarize} onChange={(v) => changeSetting("diarize", v)} label={tr("f_speakers")} />
          <span className="dust">{tr("speakers_count")}</span>
          <select value={s.speakers} disabled={!on.speakers} onChange={(e) => changeSetting("speakers", e.currentTarget.value)}>
            {SPEAKER_COUNTS.map((k) => (
              <option key={k} value={k}>
                {k === "auto" ? tr("speakers_auto") : k}
              </option>
            ))}
          </select>
        </div>
      </Field>
    </>
  );
}

const EXTRAS = [
  ["txt", "extra_txt", "tip_txt"],
  ["md", "extra_md", "tip_md"],
  ["reading", "extra_reading", "tip_reading"],
  ["punctuate", "extra_punct", "tip_punct"],
  ["markers", "extra_markers", "tip_markers"],
] as const;

async function browseOutDir(title: string): Promise<void> {
  const path = await runCommands.pickFolder(title);
  if (!path) return;
  changeSetting("output_dir", path);
  log("log_outdir", "muted", path);
}

function ExportTab({ s, caps }: Props) {
  const tr = useT();
  const on = enabledFields(s, caps);
  return (
    <>
      <Field title={tr("f_export")} caption={tr(`cap_export_${s.export}`)} tip={tr("tip_export")}>
        <Segmented
          vertical
          options={tr.options("export_options") as Record<Settings["export"], string>}
          value={s.export}
          onChange={(v) => changeSetting("export", v)}
        />
      </Field>
      <Field title={tr("f_folder")} tip={tr("tip_folder")}>
        <div className="col gap8">
          <div className="row gap6">
            <span className="literal stretch folder-label" style={{ color: s.output_dir ? "var(--chalk)" : "var(--dust)" }}>
              {s.output_dir || tr("folder_default")}
            </span>
            <Button onClick={() => void browseOutDir(tr("dir_dialog"))}>{tr("btn_change")}</Button>
          </div>
          <Switch
            checked={s.run_folder}
            onChange={(v) => changeSetting("run_folder", v)}
            label={tr("f_run_folder")}
            title={tr("tip_run_folder")}
          />
        </div>
      </Field>
      <Field title={tr("f_extra")}>
        <div className="col gap8">
          {EXTRAS.map(([name, key, tip]) => (
            <Switch
              key={name}
              checked={s[name]}
              disabled={name === "markers" ? !on.markers : !on.subs}
              onChange={(v) => changeSetting(name, v)}
              label={tr(key)}
              title={tr(tip)}
            />
          ))}
        </div>
      </Field>
    </>
  );
}

function PresetRow() {
  const tr = useT();
  const presets = usePrefs((p) => p.presets);
  const preset = usePrefs((p) => p.preset);
  const [asking, setAsking] = useState(false);
  const names = Object.keys(presets);
  return (
    <div className="row gap6">
      <span className="dust">{tr("preset_label")}</span>
      <select
        className="stretch preset"
        title={tr("tip_preset")}
        value={names.includes(preset) ? preset : ""}
        onChange={(e) => applyPreset(e.currentTarget.value)}
      >
        <option value="">{tr("preset_none")}</option>
        {names.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
      <Button title={tr("tip_preset_save")} onClick={() => setAsking(true)}>
        {tr("preset_save")}
      </Button>
      <Button kind="ghost" title={tr("tip_preset_delete")} onClick={() => void deletePreset()}>
        {tr("preset_delete")}
      </Button>
      {asking ? (
        <PromptDialog
          title={tr("preset_save")}
          label={tr("preset_name_prompt")}
          ok={tr("preset_save")}
          cancel={tr("rv_confirm_cancel")}
          onDone={(name) => {
            setAsking(false);
            if (name !== null) void savePreset(name);
          }}
        />
      ) : null}
    </div>
  );
}

export function SettingsPanel() {
  const tr = useT();
  const tab = useApp((s) => s.settingsTab);
  const settings = useApp((s) => s.settings);
  const caps = usePrefs((p) => p.caps);
  const tabs: Record<SettingsTab, string> = { cut: tr("tab_cut"), subs: tr("tab_subs"), export: tr("tab_export") };
  return (
    <div className="settings-panel">
      <PresetRow />
      <Segmented options={tabs} value={tab} onChange={setSettingsTab} title={tr("tip_tabs")} />
      <div className="settings-scroll">
        <div className="settings-page">
          {tab === "cut" ? (
            <CutTab s={settings} caps={caps} />
          ) : tab === "subs" ? (
            <SubsTab s={settings} caps={caps} />
          ) : (
            <ExportTab s={settings} caps={caps} />
          )}
        </div>
      </div>
    </div>
  );
}
