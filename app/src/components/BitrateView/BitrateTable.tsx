// Tableau de la vue Débits : par PID, nature (arbre du moteur), débits minimal, moyen et maximal
// en Mbit/s et part du multiplex telle que le moteur la rend ; puis le total du multiplex
// (`mux_bps`), sans part additionnée par l'interface.
import type { BitrateStats, PidRateView } from "@contract";
import type { JSX } from "react";
import { formatPid } from "../../format/pid";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { mbps, sharePercent, type L } from "./format";
import type { PidInfo } from "./pids";

/** Tableau des débits par PID, puis le total du multiplex. */
export function BitrateTable({
  stats,
  infos,
  upper,
  l,
  compact,
}: {
  stats: BitrateStats;
  infos: Map<number, PidInfo>;
  upper: boolean;
  l: L;
  compact: boolean;
}): JSX.Element {
  const t = useT();
  const row = (p: PidRateView): JSX.Element => {
    const info = infos.get(p.pid);
    return (
      <div role="row" key={p.pid} className="br-row" data-testid="br-row" data-pid={p.pid} data-share={p.share}>
        <span role="cell" className="br-c-pid mono">
          <span className="br-swatch br-swatch-small" style={{ background: `var(--series-${info?.slot ?? 5})` }} aria-hidden="true" />
          {formatPid(p.pid, upper)}
        </span>
        <span role="cell" className="br-c-type" data-testid="br-type" translate={info?.raw === true ? "no" : undefined}>
          {info?.label ?? ""}
        </span>
        <span role="cell" className="br-c-num br-dim mono" data-testid="br-min">
          {mbps(p.min_bps, l)}
        </span>
        <span role="cell" className="br-c-num mono" data-testid="br-mean-cell">
          {mbps(p.mean_bps, l)}
        </span>
        <span role="cell" className="br-c-num br-dim mono" data-testid="br-max">
          {mbps(p.max_bps, l)}
        </span>
        <span role="cell" className="br-c-share">
          <span className="br-bar" aria-hidden="true">
            <span style={{ width: `${Math.min(100, Math.max(0, p.share * 100))}%`, background: `var(--series-${info?.slot ?? 5})` }} />
          </span>
          <span className="br-share mono" data-testid="br-share">
            {sharePercent(p.share, l)}
          </span>
        </span>
      </div>
    );
  };
  return (
    <div className={compact ? "br-table compact" : "br-table"}>
      {stats.mux_bps === null && stats.pids.length > 0 && (
        <div className="br-no-time" role="status" data-testid="br-no-time">
          {t("br-no-time")}
        </div>
      )}
      <div role="table" aria-label={t("br-table")} data-testid="br-table">
        <div role="row" className="br-head">
          <Tooltip content={t("br-col-pid-tip")}>
            <span role="columnheader" className="br-c-pid">
              {t("br-col-pid")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-type-tip")}>
            <span role="columnheader" className="br-c-type">
              {t("br-col-type")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-min-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-min")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-avg-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-avg")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-max-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-max")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-share-tip")}>
            <span role="columnheader" className="br-c-share">
              {t("br-col-share")}
            </span>
          </Tooltip>
        </div>
        {stats.pids.map(row)}
        <div role="row" className="br-row br-total-row" data-testid="br-total-row">
          <span role="cell" className="br-c-pid" />
          <span role="cell" className="br-c-type">
            {t("br-total-row")}
          </span>
          <span role="cell" className="br-c-num br-dim mono">
            —
          </span>
          <span role="cell" className="br-c-num mono" data-testid="br-total-mean">
            {mbps(stats.mux_bps, l)}
          </span>
          <span role="cell" className="br-c-num br-dim mono">
            —
          </span>
          <span role="cell" className="br-c-share" />
        </div>
      </div>
    </div>
  );
}
