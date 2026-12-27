// Résumé de conformité de la vidéo dans la barre d'état (UI.CONF.STATUS.01) : les messages du rapport sur
// elle, comptés par le moteur (`video_sheet`), et où en est le contrôle. Sans contrôle, jamais « 0 erreur » :
// le texte le dit, l'infobulle donne la raison. Clic : la fiche, dans l'onglet Syntaxe.
import type { PassState } from "@contract";
import type { JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { canLaunch, noCountsId } from "../VideoSheet/check";
import { useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";

const STATES = {
  off: "status-conformance-off",
  waiting: "status-conformance-waiting",
  running: "status-conformance-running",
  cancelled: "status-conformance-cancelled",
  failed: "status-conformance-failed",
} as const satisfies Record<Exclude<PassState["type"], "done">, string>;

export function ConformanceStatus(): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const failureText = useFailureText();
  const checkText = useCheckText();
  const settings = useApp((x) => x.settings);
  const s = useSheetState();
  if (s === null || s.session === null || s.video === null) return null;

  const parts: string[] = [];
  const tip: string[] = [];
  let led: LedState;
  if (s.latest !== null) {
    const { pass, errors, warnings } = s.latest;
    const check = checkText(s.latest, s.indexEnded);
    const launch = canLaunch(s.latest, settings);
    const noCounts = noCountsId(s.latest);
    if (pass.type === "done") {
      led = errors > 0 ? "err" : warnings > 0 ? "warn" : noCounts !== null ? "info" : "ok";
      if (launch) tip.push(check.text);
      tip.push(t("status-conformance-tip"));
    } else {
      led = errors > 0 ? "err" : pass.type === "off" ? "off" : check.led;
      parts.push(t(STATES[pass.type]));
      tip.push(check.text);
    }
    if (launch) tip.push(t(pass.type === "off" ? "status-conformance-launch" : "status-conformance-relaunch"));
    if (noCounts === null) {
      parts.push(`${formatInt(errors, l)} ${t("sheet-errors", { n: errors })}`, `${formatInt(warnings, l)} ${t("sheet-warnings", { n: warnings })}`);
    } else if (noCounts !== "sheet-unchecked" && pass.type !== "running") {
      parts.push(t(noCounts));
    }
  } else if (s.error !== null && (s.sequences === null || s.sequences.length > 0)) {
    led = "warn";
    parts.push(t("status-conformance-unread"));
    tip.push(failureText(s.error).message);
  } else if (s.sequences?.length === 0 && s.sequencesFinal) {
    led = "warn";
    parts.push(t("status-conformance-no-params"));
    tip.push(t("status-conformance-no-params-tip"));
  } else {
    return null;
  }
  tip.push(t("status-conformance-open"));
  return (
    <Tooltip content={tip.join("\n")}>
      <button type="button" className="sb-button sb-conf" data-testid="status-conformance" onClick={() => store.getState().openSheet(null)}>
        <Led state={led} size={10} label={t(LED_LABEL_IDS[led])} />
        <span>{t("status-conformance", { state: parts.join(" · ") })}</span>
      </button>
    </Tooltip>
  );
}
