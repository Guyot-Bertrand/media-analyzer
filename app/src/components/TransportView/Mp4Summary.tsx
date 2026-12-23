// Vue Transport d'un MP4 (TransportView.dc.html, `source` mp4, fragment ou cmaf) : TR 101 290 ne
// s'applique qu'au MPEG-2 TS, la vue le dit (« TR 101 290 sans objet pour ce conteneur ») et montre
// à la place le résumé du moteur (`mp4_summary`) : tableau des pistes (track_ID, nature, codec,
// durée, échantillons, débit moyen ; sans la pseudo-piste des événements, écartée par le moteur),
// fragments d'un fMP4 et échantillons des `traf` d'aucune piste déclarée. Aucun indicateur, aucune
// analyse TR 101 290 lancée d'ici. Le bandeau segment d'une variante reste au-dessus.
import type { Mp4Summary as Mp4SummaryValue, Mp4TrackRow } from "@contract";
import { useState, type JSX } from "react";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { formatBytes, formatDecimal, formatInt, formatRate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { EmptyState, LoadingState, ViewError } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { clockLabel } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { SegmentBanner } from "./SegmentBanner";
import "./TransportView.css";

/** Colonnes du tableau des pistes : identifiant Fluent (infobulle `<id>-tip`), sauf `track_ID` (normatif). */
const COLUMNS = ["id", "kind", "codec", "duration", "samples", "rate"] as const;

export function Mp4Summary({ variant, compact = false }: { variant: boolean; compact?: boolean }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const session = ready ? sessionId : null;
  const [attempt, setAttempt] = useState(0);
  // Décomptes des pistes et des fragments grandissent pendant l'indexation : relus à sa fin.
  const q = useEngineQuery("mp4_summary", session === null ? null : { session }, {
    attempt,
    refreshOn: (e) => e.type === "index_progress" && e.index.complete,
  });
  const value: Mp4SummaryValue | null = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;

  let body: JSX.Element;
  if (session === null) body = <EmptyState led="off" title={t("tr-no-file")} />;
  else if (q.status === "error") body = <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} />;
  else if (value === null) body = <LoadingState />;
  else body = <Summary value={value} n={n} l={l} />;

  return (
    <div className={compact ? "tr compact" : "tr"} data-testid="transport-view">
      <div role="toolbar" aria-label={t("tr-toolbar")} className="tr-toolbar">
        <span className="tr-state" role="status" data-testid="tr-state" data-run="none">
          <Led state="off" size={11} label={t(LED_LABEL_IDS.off)} />
          <span>{t("transport-na-state")}</span>
        </span>
      </div>
      {session !== null && <SegmentBanner session={session} />}
      <div className="tr-body">
        <div className="tr-mp4">
          <div className="tr-na" role="status" data-testid="transport-na">
            <Led state="off" size={18} label={t(LED_LABEL_IDS.off)} />
            <div className="tr-na-text">
              <span className="tr-na-title">{t("transport-na-title")}</span>
              <span className="tr-na-body">{t(variant ? "transport-na-fragmented" : "transport-na-mp4")}</span>
            </div>
          </div>
          {body}
        </div>
      </div>
    </div>
  );
}

function Summary({ value, n, l }: { value: Mp4SummaryValue; n: (v: number) => string; l: "fr" | "en" }): JSX.Element {
  const t = useT();
  const seconds = (s: number): string => `${formatDecimal(s, 3, l)}\u00a0s`;
  const f = value.fragments;
  const u = value.untracked;
  const cell = (tr: Mp4TrackRow, c: (typeof COLUMNS)[number]): string => {
    switch (c) {
      case "id":
        return String(tr.track_id);
      case "kind":
        return t(`tree-track-kind-${tr.kind.type}`);
      case "codec":
        return tr.codec ?? tr.handler;
      case "duration":
        return tr.duration_s === null ? "—" : clockLabel(tr.duration_s);
      case "samples":
        return n(tr.samples);
      case "rate":
        return tr.mean_bps === null ? "—" : formatRate(tr.mean_bps, l);
    }
  };
  return (
    <>
      <section className="tr-mp4-section" aria-labelledby="tr-mp4-tracks">
        <span className="tr-mp4-title" id="tr-mp4-tracks">
          {t("transport-mp4-tracks")}
        </span>
        <table className="tr-mp4-table" data-testid="mp4-tracks">
          <thead>
            <tr>
              {COLUMNS.map((c) => (
                <Tooltip key={c} content={t(`transport-mp4-col-${c}-tip`)}>
                  <th scope="col" className={`tr-mp4-c-${c}`} translate={c === "id" ? "no" : undefined}>
                    {c === "id" ? "track_ID" : t(`transport-mp4-col-${c}`)}
                  </th>
                </Tooltip>
              ))}
            </tr>
          </thead>
          <tbody>
            {value.tracks.map((tr) => (
              <tr key={tr.track_id} data-testid="mp4-track-row">
                {COLUMNS.map((c) => (
                  <td key={c} className={`tr-mp4-c-${c}${c === "kind" ? "" : " mono"}`} translate={c === "codec" ? "no" : undefined}>
                    {cell(tr, c)}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
        {u !== null && (
          <p className="tr-mp4-note" data-testid="mp4-untracked">
            {t("transport-mp4-untracked", {
              trafs: n(u.trafs),
              samples: t("tree-track-samples", { n: u.samples, count: n(u.samples) }),
              size: formatBytes(u.bytes, l),
            })}
          </p>
        )}
      </section>
      <section className="tr-mp4-section" aria-labelledby="tr-mp4-frags">
        <span className="tr-mp4-title" id="tr-mp4-frags">
          {t("transport-mp4-fragments")}
        </span>
        {f === null ? (
          <div className="tr-mp4-kpis">
            <Kpi label={t("transport-mp4-fragmentation")} tip={t("transport-mp4-fragmentation-tip")} testId="mp4-fragmentation">
              {t("transport-mp4-fragmentation-none")}
            </Kpi>
          </div>
        ) : (
          <div className="tr-mp4-kpis" data-testid="mp4-fragments">
            <Kpi label={t("transport-mp4-fragments")} tip={t("transport-mp4-fragments-tip")}>
              {n(f.count)}
            </Kpi>
            <Kpi label={t("transport-mp4-durations")} tip={t("transport-mp4-durations-tip")}>
              {f.min_s === null || f.max_s === null
                ? "—"
                : f.min_s === f.max_s
                  ? seconds(f.min_s)
                  : `${seconds(f.min_s)} – ${seconds(f.max_s)}`}
            </Kpi>
            <Kpi label="sidx" tip={t("transport-mp4-sidx-tip")}>
              {t(f.sidx ? "transport-mp4-present" : "transport-mp4-absent")}
            </Kpi>
            <Kpi label="CMAF" tip={t("transport-mp4-cmaf-tip")}>
              {t(f.cmaf ? "transport-mp4-yes" : "transport-mp4-no")}
            </Kpi>
          </div>
        )}
      </section>
    </>
  );
}

function Kpi({ label, tip, testId, children }: { label: string; tip: string; testId?: string; children: string }): JSX.Element {
  return (
    <Tooltip content={tip}>
      <div className="tr-mp4-kpi" data-testid={testId}>
        <span className="tr-mp4-kpi-label">{label}</span>
        <span className="tr-mp4-kpi-value mono">{children}</span>
      </div>
    </Tooltip>
  );
}
