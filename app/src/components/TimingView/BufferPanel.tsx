// Panneau Buffer : où en est la passe des buffers de la vidéo, ce qu'elle attend, et le bouton qui la lance, l'arrête
// ou la refait. Tant qu'elle n'a pas fini, il dit que les buffers ne sont pas contrôlés.
import type { Analyses, TimingView } from "@contract";
import type { JSX } from "react";
import { EngineFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { Launch, Stop } from "./PassBanner";
import { behindText, waitText } from "./format";

/** `analyses` : `null`, pas encore lu ; ce qui en dépend n'est alors pas affirmé. */
export function BufferPanel({ view, analyses }: { view: TimingView; analyses: Analyses | null }): JSX.Element {
  const t = useT();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const pass = view.buffers;
  const wait = waitText(view.buffers_wait);
  const available = analyses?.analyses.find((a) => a.kind === "buffers")?.available;
  // La passe de cette vidéo, jamais celle d'une autre.
  const mine = analyses?.buffers?.find((x) => x.video === view.video)?.job;
  const job = mine === undefined ? null : (jobs[mine] ?? null);
  /** Pas encore demandée au moteur : il attend le mode de décodage. */
  const undecided = pass.type === "waiting" && view.buffers_wait === "decode_mode";
  const changed = pass.type === "done" && view.buffers_rules != null;
  const [why, led] = ((): [string, LedState] => {
    switch (pass.type) {
      case "waiting":
        return [undecided ? t(wait.id) : behindText(view.buffers_behind, t), "run"];
      case "running":
        return [t("timing-buffers-running", { percent: pass.percent }), "run"];
      case "cancelled":
        return [t("timing-buffers-cancelled", { percent: pass.percent }), "warn"];
      case "failed":
        if (job?.state === "failed" && job.error !== null) {
          return [t("timing-buffers-failed-why", { percent: pass.percent, reason: failureText(new EngineFailure(job.error)).message }), "err"];
        }
        return [t("timing-buffers-failed", { percent: pass.percent }), "err"];
      case "done":
        return [t(changed ? "timing-buffers-rules" : "timing-buffers-done"), "info"];
      default:
        if (available === false) return [t("timing-buffers-impossible"), "off"];
        if (view.buffers_wait === "remote_media") return [t("timing-buffers-remote"), "off"];
        return [t(view.buffers_wait === "index_incomplete" ? wait.id : "timing-buffers-off"), "off"];
    }
  })();
  const launch = available === true && !view.stale && (pass.type === "off" ? wait.launch : pass.type === "cancelled" || pass.type === "failed" || undecided || changed);
  const running = job !== null && (job.state === "pending" || job.state === "running") ? job.job : null;
  return (
    <div className="tm-card" data-testid="timing-buffers" data-pass={pass.type}>
      <Led state={led} size={18} label={t(LED_LABEL_IDS[led])} />
      <div className="tm-card-text">
        {pass.type !== "done" && (
          <Tooltip content={t("timing-buffer-tip")}>
            <span className="tm-strong tm-help" tabIndex={0} data-testid="timing-curve-buffer-state">
              {t("timing-buffers-unchecked")}
            </span>
          </Tooltip>
        )}
        <span>{why}</span>
        {(pass.type === "waiting" || pass.type === "running") && running !== null && <Stop key={running} job={running} tip={t("timing-buffers-stop-tip")} testId="timing-stop-buffers" />}
        {launch && <Launch kind="buffers" label={t(pass.type === "off" || undecided ? "timing-buffers-launch" : "timing-buffers-relaunch")} tip={t("timing-buffers-launch-tip")} testId="timing-launch-buffers" />}
      </div>
    </div>
  );
}
