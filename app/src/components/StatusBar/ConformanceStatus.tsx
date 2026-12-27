// Résumé de conformité de la vidéo dans la barre d'état (UI.CONF.STATUS.01) : les messages du rapport sur
// elle, comptés par le moteur (`video_sheet`), et où en est le contrôle. Sans contrôle, jamais « 0 erreur » :
// le texte le dit, l'infobulle donne la raison. Clic : la fiche, dans l'onglet Syntaxe.
import type { PassState } from "@contract";
import type { JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useAppStore } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { canLaunch, useCheckText } from "../VideoSheet/SheetBanner";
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
  const s = useSheetState();
  if (s === null || s.session === null || s.video === null) return null;

  const parts: string[] = [];
  const tip: string[] = [];
  let led: LedState;
  if (s.latest !== null) {
    const { pass, errors, warnings } = s.latest;
    if (pass.type === "done") {
      led = errors > 0 ? "err" : warnings > 0 ? "warn" : "ok";
      tip.push(t("status-conformance-tip"));
    } else {
      const check = checkText(s.latest, s.indexEnded);
      led = errors > 0 ? "err" : pass.type === "off" ? "off" : check.led;
      parts.push(t(STATES[pass.type]));
      tip.push(check.text);
      if (canLaunch(s.latest)) tip.push(t(pass.type === "off" ? "status-conformance-launch" : "status-conformance-relaunch"));
    }
    if (pass.type === "done" || pass.type === "cancelled" || pass.type === "failed" || errors > 0 || warnings > 0) {
      parts.push(`${formatInt(errors, l)} ${t("sheet-errors", { n: errors })}`, `${formatInt(warnings, l)} ${t("sheet-warnings", { n: warnings })}`);
    }
  } else if (s.error !== null && (s.sequences === null || s.sequences.length > 0)) {
    led = "warn";
    parts.push(t("status-conformance-unread"));
    tip.push(failureText(s.error).message);
  } else if (s.sequences?.length === 0 && s.indexEnded) {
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
