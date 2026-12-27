// Résumé de conformité de la vidéo dans la barre d'état (UI.CONF.STATUS.01) : les messages du rapport sur
// elle, comptés par le moteur (`video_sheet`), et où en est le contrôle. Sans contrôle, jamais « 0 erreur » :
// le texte le dit, l'infobulle donne la raison. Règles non jugées : leur nombre et la raison, jamais en vert. Clic : la fiche, dans l'onglet Syntaxe.
import type { PassState } from "@contract";
import type { JSX, ReactNode } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip, closeTooltips } from "../Tooltip/Tooltip";
import { type CheckView, canLaunch, gapsOf, noCountsId, uncountedFault } from "../VideoSheet/check";
import { useChangedText, useCheck, useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";
import { gapsText } from "../VideoSheet/why";

const STATES = {
  off: "status-conformance-off",
  waiting: "status-conformance-waiting",
  running: "status-conformance-running",
  cancelled: "status-conformance-cancelled",
  failed: "status-conformance-failed",
} as const satisfies Record<Exclude<PassState["type"], "done">, string>;

/** Le résumé dit la même chose que la dernière tâche de contrôle : elle n'a pas à le redire. */
export function useSaysCheck(): boolean {
  const s = useSheetState();
  const now = useCheck();
  const job = useApp((x) => syntaxJob(x.jobs));
  const several = useApp((x) => (x.session?.file?.videos.length ?? 0) > 1);
  // Fiche illisible : le résumé ne suit pas la tâche.
  if (s === null || s.latest === null || now === null) return false;
  switch (now.check.pass.type) {
    // Contrôle de la syntaxe seule.
    case "off":
      return false;
    case "waiting":
    case "running":
      return job?.state === "pending" || job?.state === "running";
    case "cancelled":
    case "failed":
      return job?.state === now.check.pass.type;
    // Finie, cette vidéo ne dit rien des autres.
    case "done":
      return !several;
  }
}

/** `children` : ce qui agit sur le contrôle en cours (« Annuler »). */
export function ConformanceStatus({ children }: { children?: ReactNode }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const failureText = useFailureText();
  const checkText = useCheckText();
  const changedText = useChangedText();
  const settings = useApp((x) => x.settings);
  const job = useApp((x) => syntaxJob(x.jobs));
  const offline = useApp((x) => x.connection !== "up");
  const now = useCheck();
  const s = useSheetState();
  const several = useApp((x) => (x.session?.file?.videos.length ?? 0) > 1);
  if (s === null || s.session === null || s.video === null) return null;

  const parts: string[] = [];
  const tip: string[] = [];
  let led: LedState;
  /** Raison d'un contrôle pas fait, et où le lancer. */
  const explain = (check: CheckView): void => {
    const { text } = checkText(check, s.indexEnded);
    if (text !== "") tip.push(text);
    if (canLaunch(check, settings, job)) tip.push(t(check.pass.type === "off" ? "status-conformance-launch" : "status-conformance-relaunch"));
  };
  if (s.latest !== null) {
    const { pass, errors, warnings } = s.latest;
    const noCounts = noCountsId(s.latest);
    const fault = uncountedFault(s.latest);
    const gaps = gapsText(gapsOf(s.latest), t);
    const bad = errors > 0 || fault === "error" ? "err" : warnings > 0 || fault === "warning" ? "warn" : null;
    if (pass.type === "done") {
      led = bad ?? (noCounts === "status-conformance-no-params" ? "warn" : noCounts !== null || gaps !== null ? "info" : "ok");
      explain(s.latest);
      tip.push(t(noCounts === "status-conformance-no-params" ? "status-conformance-unread-tip" : "status-conformance-tip"));
    } else if (pass.type === "running") {
      // La fiche n'est pas relue à chaque pas. L'avancement est celui de la tâche ; elle passe sur toutes les
      // vidéos : s'il y en a plusieurs, celui de cette vidéo.
      const own = s.checks?.find((c) => c.video === s.video)?.pass ?? pass;
      const ofVideo = own.type === "running" ? own.percent / 100 : null;
      const at = several ? ofVideo : job?.state === "running" ? job.progress : null;
      led = bad ?? (offline ? "off" : "run");
      parts.push(at === null ? t(STATES.running) : t("status-conformance-running-percent", { percent: formatInt(Math.min(99, Math.floor(at * 100)), l) }));
      tip.push(t("status-conformance-running-tip"));
      const changed = changedText(s.latest);
      if (changed !== "") tip.push(changed);
    } else {
      led = bad ?? (pass.type === "off" ? "off" : checkText(s.latest, s.indexEnded).led);
      parts.push(t(STATES[pass.type]));
      explain(s.latest);
    }
    if (errors === 0 && warnings === 0 && fault !== null) {
      parts.push(t("status-conformance-syntax"));
    } else if (noCounts === null) {
      parts.push(`${formatInt(errors, l)} ${t("sheet-errors", { n: errors })}`, `${formatInt(warnings, l)} ${t("sheet-warnings", { n: warnings })}`);
    } else if (noCounts !== "sheet-unchecked" && pass.type !== "running") {
      parts.push(t(noCounts));
    }
    if (gaps !== null) parts.push(gaps);
    if (fault !== null) tip.push(t("status-conformance-syntax-tip"));
  } else if (s.error !== null && (s.sequences === null || s.sequences.length > 0)) {
    led = "warn";
    parts.push(t("status-conformance-unread"));
    tip.push(failureText(s.error).message);
    if (now !== null) explain(now.check);
  } else if (s.sequences?.length === 0 && s.sequencesFinal) {
    led = "warn";
    parts.push(t("status-conformance-no-params"));
    tip.push(t("status-conformance-no-params-tip"));
    if (now !== null) explain(now.check);
  } else {
    return null;
  }
  tip.push(t("status-conformance-open"));
  const open = (): void => {
    // Elle couvrirait le bouton « Lancer le contrôle » du rapport.
    closeTooltips();
    store.getState().openSheet(null);
  };
  return (
    <span className="sb-group">
      <Tooltip content={tip.join("\n")}>
        <button type="button" className="sb-button sb-conf" data-testid="status-conformance" onClick={open}>
          <Led state={led} size={10} label={t(LED_LABEL_IDS[led])} />
          <span>{t("status-conformance", { state: parts.join(" · ") })}</span>
        </button>
      </Tooltip>
      {children}
    </span>
  );
}
