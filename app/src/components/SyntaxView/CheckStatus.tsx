// Contrôle de syntaxe de tout le fichier (messages au rapport) : état de la dernière tâche
// `syntax_check` de la session et son lancement (`start_analysis`).
import type { JobInfo } from "@contract";
import type { JSX } from "react";
import type { useT } from "../../i18n/I18nProvider";
import type { Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { isRewritten } from "../VideoSheet/check";

/** Dernière tâche de contrôle de syntaxe de la session. */
export function syntaxJob(jobs: Record<number, JobInfo>): JobInfo | null {
  let last: JobInfo | null = null;
  for (const j of Object.values(jobs)) {
    if (j.kind === "syntax_check" && (last === null || j.job > last.job)) last = j;
  }
  return last;
}

/** État du contrôle de syntaxe de tout le fichier, et son lancement. */
export function CheckStatus({
  job,
  launch,
  enabled,
  onStart,
  t,
  n,
  failureText,
}: {
  job: JobInfo | null;
  launch: "sent" | Failure | null;
  enabled: boolean;
  onStart: () => void;
  t: ReturnType<typeof useT>;
  n: (v: number) => string;
  failureText: (e: Failure) => { message: string; detail: string | null };
}): JSX.Element {
  const button = (labelId: string): JSX.Element => (
    <Tooltip content={t("syntax-check-tip")}>
      <button type="button" className="sx-tool" data-testid="syntax-check-run" disabled={!enabled || launch === "sent"} onClick={onStart}>
        {t(labelId)}
      </button>
    </Tooltip>
  );
  let state: { led: LedState; text: string } | null = null;
  let action: JSX.Element | null = null;
  if (job === null) {
    action = button("syntax-check-run");
  } else {
    switch (job.state) {
      case "pending":
      case "running":
        state = {
          led: "run",
          text:
            job.progress === null
              ? t("syntax-check-running")
              : t("syntax-check-progress", { percent: n(Math.floor(job.progress * 100)) }),
        };
        break;
      case "done":
        state = { led: "ok", text: t("syntax-check-done") };
        break;
      case "cancelled":
        state = { led: "warn", text: t("syntax-check-cancelled") };
        action = button("syntax-check-rerun");
        break;
      case "failed":
        state = { led: "err", text: t("syntax-check-failed") };
        // Fichier réécrit : la barre d'état dit de le rouvrir, relancer échouerait encore.
        if (!isRewritten(job)) action = button("syntax-check-rerun");
        break;
    }
  }
  const error = launch !== null && launch !== "sent" ? failureText(launch).message : null;
  return (
    <div className="sx-check" data-testid="syntax-check" data-state={job?.state ?? "none"}>
      {state !== null && (
        <span className="sx-check-state" role="status">
          <Led state={state.led} size={11} label={t(LED_LABEL_IDS[state.led])} />
          <span>{state.text}</span>
        </span>
      )}
      {action}
      {error !== null && (
        <span className="sx-check-error" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}
