// Où en est l'analyse de timing, en tête de l'onglet : pourquoi elle manque, et de quoi y remédier. Un fichier
// réécrit depuis son ouverture se rouvre : le relancer échouerait. Finie sur un fichier inchangé : rien.
import type { Analyses, TimingView } from "@contract";
import type { JSX } from "react";
import { EngineFailure } from "../../api/errors";
import { useSessionAction } from "../../hooks/useSessionAction";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { useOptionalOpenFlow } from "../OpenDialog/openFlow";
import { Tooltip } from "../Tooltip/Tooltip";
import { isRewritten } from "../VideoSheet/check";
import { waitText } from "./format";

/** Bouton qui lance une analyse, et l'échec de sa demande. */
export function Launch({ kind, label, tip, testId }: { kind: "timing" | "buffers"; label: string; tip: string; testId: string }): JSX.Element {
  const client = useClient();
  const session = useApp((s) => s.sessionId);
  const action = useSessionAction(session);
  const failureText = useFailureText();
  return (
    <>
      {action.state !== null && action.state !== "sent" && (
        <span className="tm-error" role="alert">
          {failureText(action.state).message}
        </span>
      )}
      <Tooltip content={tip}>
        <button
          type="button"
          className="tm-button"
          data-testid={testId}
          disabled={action.state === "sent"}
          onClick={(e) => {
            // Ce bouton va disparaître : le focus passe à la vue.
            if (document.activeElement === e.currentTarget) e.currentTarget.closest<HTMLElement>("[data-timing-focus]")?.focus();
            action.run((s) => client.answer("start_analysis", { session: s, kinds: [kind] }));
          }}
        >
          {label}
        </button>
      </Tooltip>
    </>
  );
}

/** Bouton qui arrête la tâche `job`, et l'échec de sa demande. */
export function Stop({ job, tip, testId }: { job: number; tip: string; testId: string }): JSX.Element {
  const t = useT();
  const client = useClient();
  const stop = useSessionAction(useApp((s) => s.sessionId));
  const failureText = useFailureText();
  return (
    <>
      {stop.state !== null && stop.state !== "sent" && (
        <span className="tm-error" role="alert">
          {failureText(stop.state).message}
        </span>
      )}
      <Tooltip content={tip}>
        <button type="button" className="tm-button" data-testid={testId} disabled={stop.state === "sent"} onClick={() => stop.run((s) => client.call("cancel_job", { session: s, job }))}>
          {t("sheet-stop")}
        </button>
      </Tooltip>
    </>
  );
}

/** Bouton qui rouvre un fichier réécrit, où cela se peut. */
export function Reopen({ testId }: { testId: string }): JSX.Element | null {
  const t = useT();
  const flow = useOptionalOpenFlow();
  const path = useApp((s) => s.session?.file?.path ?? "");
  if (flow === null || path === "") return null;
  return (
    <Tooltip content={t("sheet-reopen-tip")}>
      <button type="button" className="tm-button" data-testid={testId} onClick={() => (/^https?:\/\//i.test(path) ? flow.openUrl(path) : flow.open(path))}>
        {t("sheet-reopen")}
      </button>
    </Tooltip>
  );
}

export function PassBanner({ view, analyses }: { view: TimingView; analyses: Analyses | null }): JSX.Element | null {
  const t = useT();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const pass = view.timing;
  // Plusieurs vidéos s'analysent à la fois : la tâche de celle-ci, jamais une autre.
  const mine = analyses?.timings?.find((x) => x.video === view.video)?.job;
  const job = mine === undefined ? null : (jobs[mine] ?? null);
  const rewritten = view.stale || (pass.type === "failed" && isRewritten(job));
  if (pass.type === "done" && !rewritten) return null;

  const wait = waitText(view.timing_wait);
  const reason = pass.type === "failed" && job?.state === "failed" && job.error !== null ? failureText(new EngineFailure(job.error)).message : null;
  const [text, led] = ((): [string, LedState] => {
    if (rewritten) return [t("timing-stale"), "warn"];
    switch (pass.type) {
      case "waiting":
        return [t("timing-pass-waiting"), "run"];
      case "running":
        return [t("timing-pass-running", { percent: pass.percent }), "run"];
      case "cancelled":
        return [t("timing-pass-cancelled", { percent: pass.percent }), "warn"];
      case "failed":
        return [reason === null ? t("timing-pass-failed", { percent: pass.percent }) : t("timing-pass-failed-why", { percent: pass.percent, reason }), "err"];
      default:
        return [t(wait.id), "info"];
    }
  })();
  const running = pass.type === "running" && job?.state === "running" ? job.job : null;
  const launch = !rewritten && (pass.type === "off" ? wait.launch : pass.type === "cancelled" || pass.type === "failed");
  return (
    <div className="tm-banner" data-testid="timing-banner" data-pass={pass.type}>
      <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
      {/* Annoncé quand l'analyse change d'état, pas à chaque pour cent. */}
      <span className="tm-banner-text" {...(pass.type === "running" ? {} : { role: "status" })}>
        {text}
      </span>
      {pass.type === "running" && (
        <span className="tm-progress" role="progressbar" aria-label={t("tab-timing")} aria-valuenow={pass.percent} aria-valuemin={0} aria-valuemax={100}>
          <span style={{ width: `${pass.percent}%` }} />
        </span>
      )}
      {running !== null && <Stop key={running} job={running} tip={t("timing-stop-tip")} testId="timing-stop" />}
      {rewritten && <Reopen testId="timing-reopen" />}
      {launch && <Launch kind="timing" label={t(pass.type === "off" ? "timing-launch" : "timing-relaunch")} tip={t("timing-launch-tip")} testId="timing-launch" />}
    </div>
  );
}
