// 右の設定の欄（Python 版 gui/settings_panel.py の SettingsPanel）:
//   プリセット / カット・字幕・書き出し のタブ / 各項目（見出し・操作部品・補足の 3 段）
// 値は appStore の settings（Python 版 Settings と同じ名前・既定値）。保存・プリセット・使えない項目の無効化は、まだつないでいない。
import { useT } from "../i18n/useT";
import { setSetting, setSettingsTab } from "../state/actions";
import { useApp, type Settings, type SettingsTab } from "../state/app";
import { toFixedHalfEven } from "../util/py";
import { Button, Field, Segmented, SliderRow, Switch } from "./controls";

const stub = (what: string) => () => console.info("[SnipSync] まだ中身がありません:", what);

/** 録音の言語（Python 版 gui/settings.py の LANGUAGES）と、話者の人数（SPEAKER_COUNTS）。 */
const LANGUAGES = ["auto", "ja", "en", "zh", "ko"] as const;
const SPEAKER_COUNTS = ["auto", ...Array.from({ length: 19 }, (_, i) => String(i + 2))];

function CutTab(props: { s: Settings }) {
  const tr = useT();
  const { s } = props;
  return (
    <>
      <Field title={tr("f_method")} caption={tr("cap_method")} tip={tr("tip_method")}>
        <Segmented
          options={tr.options("method_options") as Record<Settings["cut_mode"], string>}
          value={s.cut_mode}
          onChange={(v) => setSetting("cut_mode", v)}
        />
      </Field>
      <Field title={tr("f_silence")} caption={tr("cap_silence")} tip={tr("tip_silence")}>
        <div className="row gap6">
          <Segmented
            options={tr.options("silence_options") as Record<Settings["silence"], string>}
            value={s.silence}
            onChange={(v) => setSetting("silence", v)}
          />
          <span className="dust">{tr("speed_prefix")}</span>
          <input
            key={s.speed}
            className="speed-entry"
            defaultValue={String(s.speed)}
            onBlur={(e) => {
              const v = Number(e.currentTarget.value);
              if (Number.isFinite(v) && e.currentTarget.value.trim() !== "") setSetting("speed", v);
              else e.currentTarget.value = String(s.speed);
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
          format={(v) => `${toFixedHalfEven(v, 1)} ${tr("unit_pct")}`}
          onChange={(v) => setSetting("threshold", Number(toFixedHalfEven(v, 1)))}
        />
      </Field>
      <Field title={tr("f_margin")} caption={tr("cap_margin")} tip={tr("tip_margin")}>
        <SliderRow
          lo={0}
          hi={2}
          steps={40}
          value={s.margin}
          format={(v) => `${toFixedHalfEven(v, 2)} ${tr("unit_sec")}`}
          onChange={(v) => setSetting("margin", Number(toFixedHalfEven(v, 2)))}
        />
      </Field>
    </>
  );
}

function SubsTab(props: { s: Settings }) {
  const tr = useT();
  const { s } = props;
  const langNames = tr.options("language_names");
  return (
    <>
      <Field tip={tr("tip_srt")}>
        <Switch checked={s.srt} onChange={(v) => setSetting("srt", v)} label={tr("f_srt")} />
      </Field>
      <Field title={tr("f_model")} caption={tr("cap_model")} tip={tr("tip_model")}>
        <div className="row gap6">
          <select className="stretch" value={s.model} onChange={(e) => setSetting("model", e.currentTarget.value)}>
            {Object.entries(tr.options("model_options")).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
          <Button title={tr("tip_model_folder")} onClick={stub("model_folder")}>
            {tr("btn_model_folder")}
          </Button>
        </div>
      </Field>
      <Field title={tr("f_language")} caption={tr("cap_language")} tip={tr("tip_language")}>
        <select value={s.language} onChange={(e) => setSetting("language", e.currentTarget.value)}>
          {LANGUAGES.map((k) => (
            <option key={k} value={k}>
              {k === "auto" ? tr("language_auto") : langNames[k]}
            </option>
          ))}
        </select>
      </Field>
      <Field caption={tr("cap_multilingual")} tip={tr("tip_multilingual")}>
        <Switch checked={s.multilingual} onChange={(v) => setSetting("multilingual", v)} label={tr("f_multilingual")} />
      </Field>
      <Field caption={tr("gpu_cap_none")} tip={tr("tip_gpu")}>
        <div className="row gap6">
          <Switch checked={s.gpu} onChange={(v) => setSetting("gpu", v)} label={tr("f_gpu")} />
          <Button kind="ghost" title={tr("tip_gpu_folder")} onClick={stub("gpu_folder")}>
            {tr("btn_gpu_folder")}
          </Button>
        </div>
      </Field>
      <Field title={tr("f_glossary")} tip={tr("tip_glossary")}>
        <input
          key={s.hotwords}
          className="wide-entry"
          placeholder={tr("glossary_hint")}
          defaultValue={s.hotwords}
          onBlur={(e) => setSetting("hotwords", e.currentTarget.value)}
        />
      </Field>
      <Field caption={tr("cap_review")} tip={tr("tip_review")}>
        <Switch checked={s.review} onChange={(v) => setSetting("review", v)} label={tr("f_review")} />
      </Field>
      <Field caption={tr("cap_snap")} tip={tr("tip_snap")}>
        <Switch checked={s.snap_srt} onChange={(v) => setSetting("snap_srt", v)} label={tr("f_snap")} />
      </Field>
      <Field title={tr("f_chars")} caption={tr("cap_chars")} tip={tr("tip_chars")}>
        <SliderRow
          lo={0}
          hi={40}
          steps={40}
          value={s.line_chars}
          format={(v) => (Math.trunc(v) === 0 ? tr("chars_off") : `${Math.trunc(v)} ${tr("unit_chars")}`)}
          onChange={(v) => setSetting("line_chars", Math.trunc(v))}
        />
      </Field>
      <Field caption={tr("cap_speakers")} tip={tr("tip_speakers")}>
        <div className="row gap6">
          <Switch checked={s.diarize} onChange={(v) => setSetting("diarize", v)} label={tr("f_speakers")} />
          <span className="dust">{tr("speakers_count")}</span>
          <select value={s.speakers} onChange={(e) => setSetting("speakers", e.currentTarget.value)}>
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

function ExportTab(props: { s: Settings }) {
  const tr = useT();
  const { s } = props;
  return (
    <>
      <Field title={tr("f_export")} caption={tr(`cap_export_${s.export}`)} tip={tr("tip_export")}>
        <Segmented
          vertical
          options={tr.options("export_options") as Record<Settings["export"], string>}
          value={s.export}
          onChange={(v) => setSetting("export", v)}
        />
      </Field>
      <Field title={tr("f_folder")} tip={tr("tip_folder")}>
        <div className="col gap8">
          <div className="row gap6">
            <span className="literal stretch folder-label">{s.output_dir || tr("folder_default")}</span>
            <Button onClick={stub("output_dir")}>{tr("btn_change")}</Button>
          </div>
          <Switch
            checked={s.run_folder}
            onChange={(v) => setSetting("run_folder", v)}
            label={tr("f_run_folder")}
            title={tr("tip_run_folder")}
          />
        </div>
      </Field>
      <Field title={tr("f_extra")}>
        <div className="col gap8">
          {EXTRAS.map(([name, key, tip]) => (
            <Switch key={name} checked={s[name]} onChange={(v) => setSetting(name, v)} label={tr(key)} title={tr(tip)} />
          ))}
        </div>
      </Field>
    </>
  );
}

export function SettingsPanel() {
  const tr = useT();
  const tab = useApp((s) => s.settingsTab);
  const settings = useApp((s) => s.settings);
  const tabs: Record<SettingsTab, string> = { cut: tr("tab_cut"), subs: tr("tab_subs"), export: tr("tab_export") };
  return (
    <div className="settings-panel">
      <div className="row gap6">
        <span className="dust">{tr("preset_label")}</span>
        <select className="stretch preset" title={tr("tip_preset")} defaultValue="">
          <option value="">{tr("preset_none")}</option>
        </select>
        <Button title={tr("tip_preset_save")} onClick={stub("preset_save")}>
          {tr("preset_save")}
        </Button>
        <Button kind="ghost" title={tr("tip_preset_delete")} onClick={stub("preset_delete")}>
          {tr("preset_delete")}
        </Button>
      </div>
      <Segmented options={tabs} value={tab} onChange={setSettingsTab} />
      <div className="settings-scroll">
        <div className="settings-page">
          {tab === "cut" ? <CutTab s={settings} /> : tab === "subs" ? <SubsTab s={settings} /> : <ExportTab s={settings} />}
        </div>
      </div>
    </div>
  );
}
