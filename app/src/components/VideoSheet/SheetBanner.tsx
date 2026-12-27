// Où en est le contrôle de conformité de la vidéo, en tête de la fiche : pourquoi il manque des verdicts,
// et de quoi y remédier (UI.SHEET.01, décision R14 du porteur). Un contrôle qui attend une demande dit sa
// raison et porte « Lancer le contrôle » ; en cours, sa progression et « Interrompre » ; interrompu ou en
// échec, « Relancer le contrôle ». Fini : rien.
import type { AnalysisWait, VideoSheet } from "@contract";
import type { JSX, RefObject } from "react";
import { useSessionAction } from "../../hooks/useSessionAction";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { EngineFailure } from "../../api/errors";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { useOptionalSettingsFlow } from "../SettingsDialog/settingsFlow";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";

/** Raison d'un contrôle qui n'est pas parti seul, et si une demande le lance. */
export const WAIT_TEXTS = {
  remote_media: { id: "sheet-wait-remote-media", launch: true },
  on_demand: { id: "sheet-wait-on-demand", launch: true },
  software_decoding: { id: "sheet-wait-software-decoding", launch: true },
  conformance_off: { id: "sheet-wait-conformance-off", launch: true },
  no_rule: { id: "sheet-wait-no-rule", launch: false },
  index_incomplete: { id: "sheet-wait-index-incomplete", launch: false },
} as const satisfies Record<AnalysisWait, { id: string; launch: boolean }>;

/** Texte de la raison ; sans raison connue : pas lancé, sans plus. */
export function waitOf(wait: AnalysisWait | null | undefined): { id: string; launch: boolean } {
  return wait != null && Object.hasOwn(WAIT_TEXTS, wait) ? WAIT_TEXTS[wait] : { id: "sheet-wait-unknown", launch: true };
}

/** Une demande lance (ou relance) le contrôle. */
export function canLaunch(sheet: Pick<VideoSheet, "pass" | "wait">): boolean {
  switch (sheet.pass.type) {
    case "off":
      return waitOf(sheet.wait).launch;
    case "cancelled":
    case "failed":
      return true;
    default:
      return false;
  }
}

/** Bouton qui lance le contrôle de la vidéo, et l'échec de sa demande. */
export function LaunchCheck({ again, buttonRef }: { again: boolean; buttonRef?: RefObject<HTMLButtonElement | null> }): JSX.Element {
  const t = useT();
  const client = useClient();
  const session = useApp((s) => s.sessionId);
  const failureText = useFailureText();
  const action = useSessionAction(session);
  const failed = action.state !== null && action.state !== "sent" ? failureText(action.state).message : null;
  return (
    <>
      {failed !== null && (
        <span className="vsh-banner-error" role="alert">
          {failed}
        </span>
      )}
      <Tooltip content={t("sheet-launch-tip")}>
        <button
          type="button"
          ref={buttonRef}
          className="vsh-button vsh-primary"
          data-testid="sheet-launch"
          disabled={action.state === "sent"}
          onClick={() => action.run((s) => client.answer("start_analysis", { session: s, kinds: ["syntax"] }))}
        >
          {t(again ? "sheet-relaunch" : "sheet-launch")}
        </button>
      </Tooltip>
    </>
  );
}

export function SheetBanner({
  sheet,
  indexEnded,
  launchRef,
}: {
  sheet: VideoSheet;
  indexEnded: boolean;
  launchRef: RefObject<HTMLButtonElement | null>;
}): JSX.Element | null {
  const t = useT();
  const client = useClient();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const session = useApp((s) => s.sessionId);
  const settings = useOptionalSettingsFlow();
  const stop = useSessionAction(session);
  const { pass } = sheet;
  if (pass.type === "done") return null;

  const job = syntaxJob(jobs);
  let text: string;
  switch (pass.type) {
    case "off":
      text = t(waitOf(sheet.wait).id);
      break;
    case "waiting":
      text = t(indexEnded ? "sheet-pass-waiting" : "sheet-pass-waiting-index");
      break;
    case "running":
      text = t("sheet-pass-running", { percent: pass.percent });
      break;
    case "cancelled":
      text = t("sheet-pass-cancelled", { percent: pass.percent });
      break;
    case "failed": {
      const error = job?.state === "failed" ? job.error : null;
      text =
        error === null
          ? t("sheet-pass-failed", { percent: pass.percent })
          : t("sheet-pass-failed-why", { percent: pass.percent, reason: failureText(new EngineFailure(error)).message });
      break;
    }
  }
  const led = pass.type === "running" || pass.type === "waiting" ? "run" : pass.type === "failed" ? "err" : pass.type === "cancelled" ? "warn" : "info";
  const stopError = stop.state !== null && stop.state !== "sent" ? failureText(stop.state).message : null;
  const running = pass.type === "running" && job !== null && job.state === "running" ? job.job : null;
  return (
    <div className="vsh-banner" role="region" aria-label={t("sheet-banner")} data-testid="sheet-banner" data-pass={pass.type}>
      <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
      <span className="vsh-banner-text">{text}</span>
      {pass.type === "running" && (
        <span className="vsh-progress" role="progressbar" aria-label={t("sheet-banner")} aria-valuenow={pass.percent} aria-valuemin={0} aria-valuemax={100}>
          <span className="vsh-progress-fill" style={{ width: `${pass.percent}%` }} />
        </span>
      )}
      {stopError !== null && (
        <span className="vsh-banner-error" role="alert">
          {stopError}
        </span>
      )}
      {running !== null && (
        <Tooltip content={t("sheet-stop-tip")}>
          <button type="button" className="vsh-button" disabled={stop.state === "sent"} onClick={() => stop.run((s) => client.call("cancel_job", { session: s, job: running }))}>
            {t("sheet-stop")}
          </button>
        </Tooltip>
      )}
      {canLaunch(sheet) && <LaunchCheck again={pass.type !== "off"} buttonRef={launchRef} />}
      {pass.type === "off" && sheet.wait === "no_rule" && settings !== null && (
        <Tooltip content={t("sheet-open-settings-tip")}>
          <button type="button" className="vsh-button" onClick={() => settings.openSettings("video")}>
            {t("sheet-open-settings")}
          </button>
        </Tooltip>
      )}
    </div>
  );
}
