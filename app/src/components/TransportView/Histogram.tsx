// Mini-histogramme d'un indicateur sur la durée du fichier (TransportView.dc.html) : parts de
// `tr_histogram` (occurrences le long du fichier, en octets), relues quand le tableau de bord
// avance. Sans occurrence (total du moteur à 0), aucune lecture : toutes les parts sont vides.
// Pendant l'analyse, les parts au-delà des octets déjà lus sont « à venir ».
import { HIST_BUCKETS, type AnalysisRef, type IndicatorStateName, type TrIndicatorCode } from "@contract";
import type { JSX } from "react";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useFailureText } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";

/** Parts demandées (au plus `HIST_BUCKETS`). */
export const HIST_POINTS = Math.min(48, HIST_BUCKETS);

export function Histogram({
  session,
  code,
  pids,
  total,
  state,
  analysis,
}: {
  session: number;
  code: TrIndicatorCode;
  /** PID du filtre (un PID, ou ceux d'un programme : le moteur somme leurs parts) ; vide : tous. */
  pids: number[];
  total: number;
  state: IndicatorStateName | null;
  analysis: AnalysisRef;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const failureText = useFailureText();
  const asked = total > 0;
  const q = useCoalescedQuery(
    "tr_histogram",
    asked ? { session, indicator: code, pid: null, pids, points: HIST_POINTS } : null,
    `${analysis.run}:${analysis.bytes_done}:${total}`,
  );
  const value = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  const running = analysis.state === "running";
  const tone = state === "error" ? "err" : "warn";
  let buckets: number[];
  let from = 0;
  let to = analysis.bytes_total;
  if (!asked) {
    buckets = Array<number>(HIST_POINTS).fill(0);
  } else if (value !== null) {
    buckets = value.buckets;
    from = value.offset_from;
    to = value.offset_to;
  } else {
    buckets = [];
  }
  const busy = asked && q.status === "loading";
  const failed = asked && q.status === "error" ? failureText(q.error).message : null;
  const n = buckets.length;
  const cell = (
    <span
      role="gridcell"
      className="tr-c-dist tr-hist"
      aria-label={t("tr-hist", { count: total, total: formatInt(total, locale === "en" ? "en" : "fr") })}
      aria-busy={busy || undefined}
      data-testid="tr-hist"
      data-state={failed !== null ? "error" : busy && value === null ? "loading" : "ready"}
    >
      {buckets.map((count, i) => {
        const start = from + ((to - from) * i) / Math.max(1, n);
        const pending = running && start >= analysis.bytes_done;
        const cls = pending ? "tr-bin tr-bin-pending" : count > 0 ? `tr-bin tr-bin-${tone}` : "tr-bin tr-bin-zero";
        return <span key={i} className={cls} data-testid="tr-bin" data-hit={count > 0} />;
      })}
    </span>
  );
  // Échec de lecture dit par l'infobulle commune (jamais un `title` natif, revue finale V-m1).
  return failed === null ? cell : <Tooltip content={failed}>{cell}</Tooltip>;
}
