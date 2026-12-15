// Informations PCR (`pcr_info`) du PID du PCR choisi parmi ceux des programmes de l'arbre : par
// groupe de tranches de 100 ms d'arrivée, débit moyen (pente de la dernière minute), écarts
// extrêmes à cette droite et PCR jugés, tels que le moteur les rend. Relues quand le tableau de
// bord avance.
import type { AnalysisRef } from "@contract";
import { useState, type JSX } from "react";
import { formatPid } from "../../format/pid";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import { formatInt, formatRate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { KeyValue } from "../DataPanel/KeyValue";
import { Tooltip } from "../Tooltip/Tooltip";
import { formatArrival } from "./indicators";

/** Colonnes du tableau des PCR (`tr-pcr-col-<colonne>` et son infobulle). */
const PCR_COLUMNS = ["time", "rate", "dev-min", "dev-max", "pcrs"] as const;

/** Groupes demandés. */
export const PCR_POINTS = 16;
/** Ticks de 27 MHz d'une tranche de 100 ms. */
const SLICE_TICKS = 2_700_000;

export function PcrPanel({
  session,
  pcrPids,
  analysis,
}: {
  session: number;
  pcrPids: number[];
  analysis: AnalysisRef;
}): JSX.Element | null {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const [chosen, setChosen] = useState<number | null>(null);
  const [attempt, setAttempt] = useState(0);
  const pid = chosen !== null && pcrPids.includes(chosen) ? chosen : (pcrPids[0] ?? null);
  const q = useCoalescedQuery(
    "pcr_info",
    pid === null ? null : { session, pid, points: PCR_POINTS },
    `${analysis.run}:${analysis.bytes_done}`,
    attempt,
  );
  if (pid === null) return null;
  const value = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  const ns = (v: number): string => `${formatInt(v, l)}\u00a0ns`;
  let body: JSX.Element;
  if (q.status === "error") {
    body = <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} />;
  } else if (value === null) {
    body = <LoadingState />;
  } else if (value.rows.length === 0) {
    body = (
      <span className="tr-pcr-empty" data-testid="tr-pcr-empty">
        {t(analysis.state === "running" ? "tr-pcr-pending" : "tr-pcr-none")}
      </span>
    );
  } else {
    body = (
      <Tooltip content={t("tr-pcr-table-tip")}>
        <table className="tr-pcr-table" tabIndex={0} aria-label={t("tr-pcr")}>
          <thead>
            <tr>
              {PCR_COLUMNS.map((c) => (
                <Tooltip key={c} content={t(`tr-pcr-col-${c}-tip`)}>
                  <th scope="col">{t(`tr-pcr-col-${c}`)}</th>
                </Tooltip>
              ))}
            </tr>
          </thead>
          <tbody>
            {value.rows.map((r) => (
              <tr key={r.slice} data-testid="tr-pcr-row">
                <td className="mono">{formatArrival(r.slice * SLICE_TICKS)}</td>
                <td className="mono">{formatRate(r.mean_bps, l)}</td>
                <td className="mono">{ns(r.dev_min_ns)}</td>
                <td className="mono">{ns(r.dev_max_ns)}</td>
                <td className="mono">{formatInt(r.pcrs, l)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </Tooltip>
    );
  }
  return (
    <section className="tr-pcr" aria-label={t("tr-pcr")} data-testid="tr-pcr">
      <div className="tr-pcr-head">
        <span className="tr-pcr-title">{t("tr-pcr")}</span>
        {pcrPids.length > 1 ? (
          <Tooltip content={t("tr-pcr-pid-tip")}>
            <select
              className="tr-select"
              aria-label={t("tr-pcr-pid")}
              value={pid}
              data-testid="tr-pcr-pid"
              onChange={(e) => setChosen(Number(e.target.value))}
            >
              {pcrPids.map((p) => (
                <option key={p} value={p}>
                  {formatPid(p, upper)}
                </option>
              ))}
            </select>
          </Tooltip>
        ) : (
          <KeyValue keyId="tr-pcr-pid" tipId="tr-pcr-pid-tip" value={formatPid(pid, upper)} />
        )}
      </div>
      {body}
    </section>
  );
}
