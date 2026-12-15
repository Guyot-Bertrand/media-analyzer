// Section TS / TR 101 290 des réglages (TS.TR.CFG.01) : lancement des analyses, TEI, fenêtre du
// débit moyen (bornes du contrat), indicateurs des priorités 1 et 2 avec leurs seuils, 1.6 sur
// tous les flux. Codes et noms des indicateurs : ceux du moteur (`INDICATOR_NAMES`), jamais traduits.
import { MEAN_RATE_WINDOW_S_MAX, MEAN_RATE_WINDOW_S_MIN, type LaunchPolicy, type TrIndicatorCode } from "@contract";
import type { JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { INDICATOR_NAMES } from "../TransportView/indicators";
import { Check, Choice, Group, NumberInput } from "./controls";
import { INDICATORS, P1, P2, THRESHOLDS, editSettings, setNumber, type SectionProps } from "./model";

export function TrSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const n = (v: number): string => formatInt(v, locale === "en" ? "en" : "fr");
  const s = d.settings;
  const unit = (u: string): string => t(`set-unit-${u}`);
  const toggle = (code: TrIndicatorCode, on: boolean): void =>
    editSettings(edit, (x) => {
      const set = new Set(x.tr101290.enabled);
      if (on) set.add(code);
      else set.delete(code);
      // Ordre des indicateurs de la norme.
      return { ...x, tr101290: { ...x.tr101290, enabled: INDICATORS.filter((c) => set.has(c)) } };
    });
  const indicator = (code: TrIndicatorCode): JSX.Element => {
    const name = INDICATOR_NAMES[code];
    const thr = THRESHOLDS[code];
    const on = s.tr101290.enabled.includes(code);
    return (
      <Check key={code} label={name} term num={code} tip={t(`term-${name}`)} checked={on} testId={`set-ind-${code}`} onChange={(v) => toggle(code, v)}>
        {thr !== undefined && (
          <NumberInput
            rowLabel={`${code} ${name}`}
            label={t(`set-thr-${thr.label}`)}
            unit={unit(thr.unit)}
            tip={t("set-thr-tip")}
            value={d.numbers[thr.field]}
            invalid={invalid(thr.field)}
            disabled={!on}
            onChange={(v) => setNumber(edit, thr.field, v)}
          />
        )}
      </Check>
    );
  };
  return (
    <>
      <Group title={t("set-grp-general")}>
        <Choice<LaunchPolicy>
          label={t("set-launch")}
          tip={t("set-launch-tip")}
          value={s.analysis.launch}
          options={[
            { value: "auto", label: t("set-launch-auto") },
            { value: "on_demand", label: t("set-launch-on-demand") },
            { value: "always", label: t("set-launch-always") },
          ]}
          onChange={(launch) => editSettings(edit, (x) => ({ ...x, analysis: { ...x.analysis, launch } }))}
        />
        <Check
          label={t("set-tei")}
          tip={t("set-tei-tip")}
          checked={s.tr101290.ignore_tei}
          onChange={(ignore_tei) => editSettings(edit, (x) => ({ ...x, tr101290: { ...x.tr101290, ignore_tei } }))}
        />
        <div className="set-row">
          <span className="set-row-label">{t("set-rate-window")}</span>
          <NumberInput
            rowLabel={t("set-rate-window")}
            label=""
            unit={unit("s")}
            tip={t("set-rate-window-tip", { min: n(MEAN_RATE_WINDOW_S_MIN), max: n(MEAN_RATE_WINDOW_S_MAX) })}
            value={d.numbers.mean_rate_window_s}
            invalid={invalid("mean_rate_window_s")}
            onChange={(v) => setNumber(edit, "mean_rate_window_s", v)}
          />
        </div>
      </Group>
      <Group title={t("tr-p1")}>
        {P1.map(indicator)}
        <Check
          label={t("set-pid-all")}
          tip={t("set-pid-all-tip")}
          checked={s.tr101290.pid_missing_all_streams}
          onChange={(v) => editSettings(edit, (x) => ({ ...x, tr101290: { ...x.tr101290, pid_missing_all_streams: v } }))}
        />
      </Group>
      <Group title={t("tr-p2")}>{P2.map(indicator)}</Group>
    </>
  );
}
