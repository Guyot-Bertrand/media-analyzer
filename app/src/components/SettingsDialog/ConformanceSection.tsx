// Section Conformité vidéo des réglages (Reglages.dc.html, UI.CONF.SET.01) : contrôle après l'indexation, et
// les sept sous-familles de règles. DVB est coupée par défaut et sans effet hors d'un TS (VCONF.DVB.01). Un
// changement vaut pour le contrôle suivant ; la fiche et le rapport disent celui qui est d'avant.
import { useId, type JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { RULES, conformanceOf } from "../VideoSheet/check";
import type { RuleFamily } from "../VideoSheet/why";
import { Check, Group } from "./controls";
import { editConformance, type SectionProps } from "./model";

/** Libellé et infobulle ; les libellés sont ceux du rapport. */
const TEXTS = {
  order: { label: "report-sub-video-order", tip: "report-sub-video-order-tip" },
  profile: { label: "report-sub-video-profile", tip: "report-sub-video-profile-tip" },
  level: { label: "report-sub-video-level", tip: "report-sub-video-level-tip" },
  output: { label: "report-sub-video-output", tip: "report-sub-video-output-tip" },
  systems: { label: "report-sub-video-systems-full", tip: "report-sub-video-systems-tip" },
  dvb: { label: "set-conf-dvb", tip: "report-sub-video-dvb-tip" },
  hdr: { label: "report-sub-video-hdr", tip: "report-sub-video-hdr-tip" },
} as const satisfies Record<RuleFamily, { label: string; tip: string }>;

export function ConformanceSection({ draft, edit }: SectionProps): JSX.Element {
  const t = useT();
  const noteId = `${useId()}-dvb-note`;
  const c = conformanceOf(draft.settings);
  return (
    <>
      <Group title={t("set-conf-grp-check")}>
        <Check label={t("set-conf-auto")} tip={t("set-conf-auto-tip")} checked={c.auto} testId="set-conf-auto" onChange={(auto) => editConformance(edit, { auto })} />
      </Group>
      <Group title={t("set-conf-grp-rules")}>
        {RULES.map((f) => (
          <Check
            key={f}
            label={t(TEXTS[f].label)}
            tip={t(TEXTS[f].tip)}
            checked={c[f]}
            testId={`set-conf-${f}`}
            {...(f === "dvb" ? { describedBy: noteId } : {})}
            onChange={(on) => editConformance(edit, { [f]: on })}
          />
        ))}
        <p id={noteId} className="set-note">
          {t("set-conf-dvb-note")}
        </p>
      </Group>
    </>
  );
}
