// Section Timing et buffers des réglages (Reglages.dc.html, UI.TIMING.08) : seuil de dérive, moment de la passe des
// buffers, sous-familles « timing » et « buffer ». Le seuil et les règles de timing s'appliquent sans relire le
// fichier ; un changement de règles ne refait jamais seul la passe des buffers, et la note du pied le dit.
import { DRIFT_THRESHOLD_MS_MAX } from "@contract";
import { useId, type JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Check, Choice, Group, NumberInput } from "./controls";
import { editTiming, setNumber, timingSettingsOf, type SectionProps } from "./model";

export function TimingSection({ draft, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const id = useId();
  const [zeroId, noteId] = [`${id}-zero`, `${id}-note`];
  const c = timingSettingsOf(draft.settings);
  return (
    <>
      <Group title={t("set-timing-grp-drift")}>
        <div className="set-row">
          <span className="set-row-label">{t("set-timing-threshold")}</span>
          <NumberInput
            rowLabel={t("set-timing-threshold")}
            label=""
            unit={t("set-unit-ms")}
            tip={t("set-timing-threshold-tip", { max: DRIFT_THRESHOLD_MS_MAX })}
            value={draft.numbers.drift_threshold_ms}
            invalid={invalid("drift_threshold_ms")}
            describedBy={zeroId}
            onChange={(v) => setNumber(edit, "drift_threshold_ms", v)}
          />
        </div>
        <p id={zeroId} className="set-note">
          {t("set-timing-threshold-note")}
        </p>
      </Group>
      <Group title={t("set-timing-grp-pass")}>
        <Choice
          label={t("set-timing-launch")}
          tip={t("set-timing-launch-tip")}
          value={c.buffers}
          options={[
            { value: "on_open", label: t("set-timing-on-open") },
            { value: "after_index", label: t("set-timing-after-index") },
          ]}
          onChange={(buffers) => editTiming(edit, { buffers })}
        />
      </Group>
      <Group title={t("set-conf-grp-rules")}>
        <Check label={t("report-sub-video-timing")} tip={t("set-timing-timing-tip")} checked={c.timing} testId="set-timing-timing" onChange={(timing) => editTiming(edit, { timing })} />
        <Check
          label={t("report-sub-video-buffer")}
          tip={t("set-timing-buffer-tip")}
          checked={c.buffer}
          testId="set-timing-buffer"
          describedBy={noteId}
          onChange={(buffer) => editTiming(edit, { buffer })}
        />
        <p id={noteId} className="set-note">
          {t("set-timing-buffer-note")}
        </p>
      </Group>
    </>
  );
}
