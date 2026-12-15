// Section Vidéo des réglages (SET.VIDEO.01) : décodage matériel, nombre de GOP par saut (bornes du
// contrat), formats imposés par extension (`formats.extensions`) : extension vide ou saisie deux
// fois refusée à la saisie (`normalizeExtensions`), ligne ajoutée prise au focus.
import { JUMP_GOPS_MAX, JUMP_GOPS_MIN, type FormatChoice, type HwDecode } from "@contract";
import { useEffect, useId, useRef, type JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { FORMAT_CHOICES } from "../FormatChoiceDialog/FormatChoiceDialog";
import { Tooltip } from "../Tooltip/Tooltip";
import { Check, Group, NumberInput } from "./controls";
import { editSettings, extensionErrors, newExtKey, setNumber, type SectionProps } from "./model";

export function VideoSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const n = (v: number): string => formatInt(v, locale === "en" ? "en" : "fr");
  const id = useId();
  const s = d.settings;
  const extRefs = useRef(new Map<number, HTMLInputElement>());
  const focusExt = useRef<number | null>(null);
  const extErrors = extensionErrors(d.extensions);

  // Extension ajoutée : son champ prend le focus une fois rendu.
  useEffect(() => {
    if (focusExt.current === null) return;
    extRefs.current.get(focusExt.current)?.focus();
    focusExt.current = null;
  });

  return (
    <>
      <Group title={t("set-grp-decoding")}>
        <Check
          label={t("set-hw")}
          tip={t("set-hw-tip")}
          checked={s.video.hw_decode === "auto"}
          onChange={(v) => editSettings(edit, (x) => ({ ...x, video: { ...x.video, hw_decode: (v ? "auto" : "off") satisfies HwDecode } }))}
        />
        <div className="set-row">
          <span className="set-row-label">{t("set-gops")}</span>
          <NumberInput
            rowLabel={t("set-gops")}
            label=""
            unit={t("set-gops-unit")}
            tip={t("set-gops-tip", { min: n(JUMP_GOPS_MIN), max: n(JUMP_GOPS_MAX) })}
            value={d.numbers.jump_gops}
            invalid={invalid("jump_gops")}
            onChange={(v) => setNumber(edit, "jump_gops", v)}
          />
        </div>
      </Group>
      <Group title={t("set-grp-formats")}>
        {d.extensions.length === 0 && <p className="set-note">{t("set-ext-none")}</p>}
        {d.extensions.map((r) => {
          const err = extErrors.get(r.key);
          const errId = `${id}-ext-${r.key}`;
          return (
            <div key={r.key} className="set-row set-ext-row">
              <Tooltip content={t("set-ext-tip")}>
                <input
                  ref={(el) => {
                    if (el === null) extRefs.current.delete(r.key);
                    else extRefs.current.set(r.key, el);
                  }}
                  type="text"
                  className="set-input set-ext mono"
                  aria-label={t("set-ext")}
                  aria-invalid={err !== undefined || undefined}
                  aria-describedby={err === undefined ? undefined : errId}
                  spellCheck={false}
                  value={r.ext}
                  onChange={(e) => {
                    const ext = e.currentTarget.value;
                    edit((x) => ({ ...x, extensions: x.extensions.map((y) => (y.key === r.key ? { ...y, ext } : y)) }));
                  }}
                />
              </Tooltip>
              <Tooltip content={t("set-ext-format-tip")}>
                <select
                  className="set-select"
                  aria-label={t("set-ext-format")}
                  value={r.format}
                  onChange={(e) => {
                    const format = e.currentTarget.value as FormatChoice;
                    edit((x) => ({ ...x, extensions: x.extensions.map((y) => (y.key === r.key ? { ...y, format } : y)) }));
                  }}
                >
                  {FORMAT_CHOICES.map((f) => (
                    <option key={f} value={f}>
                      {t(`fmt-${f}`)}
                    </option>
                  ))}
                </select>
              </Tooltip>
              <Tooltip content={t("set-ext-remove-tip")}>
                <button
                  type="button"
                  className="set-button"
                  onClick={() => edit((x) => ({ ...x, extensions: x.extensions.filter((y) => y.key !== r.key) }))}
                >
                  {t("set-ext-remove")}
                </button>
              </Tooltip>
              {err !== undefined && (
                <span id={errId} className="set-error">
                  {err.kind === "empty" ? t("set-ext-empty") : t("set-ext-collision", { ext: err.ext })}
                </span>
              )}
            </div>
          );
        })}
        <div className="set-row">
          <Tooltip content={t("set-ext-add-tip")}>
            <button
              type="button"
              className="set-button"
              onClick={() => {
                const key = newExtKey();
                edit((x) => ({ ...x, extensions: [...x.extensions, { key, ext: "", format: "ts" }] }));
                focusExt.current = key;
              }}
            >
              {t("set-ext-add")}
            </button>
          </Tooltip>
        </div>
      </Group>
    </>
  );
}
