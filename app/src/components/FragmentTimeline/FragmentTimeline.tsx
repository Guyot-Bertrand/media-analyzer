// Frise des fragments d'un fMP4 (G3, FragmentTimeline.dc.html, MP4.PARSE.03) : un bloc par fragment
// sur sa piste de référence, placé par son `tfdt` et sa durée en temps de décodage (horloge commune,
// Tâche 17b), ou à sa place dans la présentation quand le moteur la donne (DASH, `start_s` : le média
// de chaque Period a son propre temps) ; trous et recouvrements (écart au fragment précédent de la piste au-delà de 1 ms) en
// rouge, points d'accès, `emsg`, références `sidx`, segments reconstitués hachurés. Au-delà de
// `MAX_TIMELINE_BLOCKS` fragments, le moteur rend des agrégats, dessinés comme tels (jamais tous les
// fragments en mémoire). Un clic sur un fragment choisit son segment (sa ligne de la table), ou le
// fragment d'un fMP4 local (ligne du fragment). Un fragment sans `tfdt` n'est pas placé : leur nombre
// est dit en tête. Rien n'est lu tant que la frise est repliée.
import { MAX_TIMELINE_BLOCKS, type FragmentBlock, type FragmentTimeline as Timeline, type SessionId } from "@contract";
import { useEffect, useMemo, useState, type JSX } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { formatDecimal, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led, LED_LABEL_IDS } from "../Led/Led";
import { seconds, timecode } from "../SegmentsView/format";
import { useOttVersion } from "../SegmentsView/paged";
import { Tooltip } from "../Tooltip/Tooltip";
import "./FragmentTimeline.css";

/** Écart toléré entre deux fragments (s), celui du moteur (`GAP_TOLERANCE_S`). */
export const GAP_TOLERANCE_S = 0.001;

export interface FragmentTimelineProps {
  session: SessionId;
  /** Ligne de la table choisie : segment d'une variante, fragment d'un fMP4 local. */
  onPick: (row: number) => void;
  /** Ligne choisie (mise en évidence de ses fragments). */
  selected?: number | null;
  compact?: boolean;
  folded?: boolean;
  onFold?: () => void;
}

const rowOf = (b: FragmentBlock): number => b.segment ?? b.fragment;
const fault = (gap: number | null): "gap" | "overlap" | null => (gap === null ? null : gap > GAP_TOLERANCE_S ? "gap" : gap < -GAP_TOLERANCE_S ? "overlap" : null);

export function FragmentTimeline({ session, onPick, selected = null, compact = false, folded = false, onFold }: FragmentTimelineProps): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const failureText = useFailureText();
  const version = useOttVersion();

  const [read, setRead] = useState<{ session: SessionId; value: Timeline | null; error: Failure | null } | null>(null);
  useEffect(() => {
    if (folded) return;
    const ctrl = new AbortController();
    client.query("fragment_timeline", { session }, { signal: ctrl.signal }).then(
      (value) => setRead({ session, value, error: null }),
      (e: unknown) => {
        if (!isAbort(e) && !ctrl.signal.aborted) setRead({ session, value: null, error: asFailure(e) });
      },
    );
    return () => ctrl.abort();
  }, [client, session, folded, version]);
  const current = read !== null && read.session === session ? read : null;
  const value = current?.value ?? null;

  const view = useMemo(() => (value === null ? null : geometry(value)), [value]);
  const gaps = view === null ? 0 : view.gaps;
  const overlaps = view === null ? 0 : view.overlaps;
  const ms = (v: number): string => {
    const a = Math.abs(v) * 1000;
    return formatDecimal(a, a < 10 ? 1 : 0, l);
  };

  const legend = (
    [
      ["frag", "ft-sw--frag"],
      ["recon", "ft-sw--recon"],
      ["rap", "ft-sw--rap"],
      ["emsg", "ft-sw--emsg"],
      ["fault", "ft-sw--fault"],
    ] as const
  ).slice(0, compact ? 2 : 5);

  return (
    <div className={compact ? "ft compact" : "ft"} data-testid="frag-timeline" data-folded={folded || undefined}>
      <div className="ft-head">
        {onFold !== undefined && (
          <Tooltip content={t("frag-timeline-fold-tip")}>
            <button type="button" className="ft-fold" aria-expanded={!folded} aria-label={t(folded ? "frag-timeline-unfold" : "frag-timeline-fold")} onClick={onFold}>
              <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ transform: folded ? "rotate(-90deg)" : undefined }}>
                <path d="M6 9l6 6 6-6" />
              </svg>
            </button>
          </Tooltip>
        )}
        <span className="ft-title">{t("frag-timeline-title")}</span>
        {!folded && view !== null && <span className="ft-sub">{t(view.presented ? "frag-timeline-sub-dash" : "frag-timeline-sub", { count: view.count, n: formatInt(view.count, l) })}</span>}
        {!folded && gaps + overlaps > 0 && (
          <span className="ft-summary" data-testid="ft-summary">
            <Led state="err" size={10} label={t(LED_LABEL_IDS.err)} />
            {[gaps > 0 ? t("frag-timeline-gaps", { count: gaps, n: formatInt(gaps, l) }) : null, overlaps > 0 ? t("frag-timeline-overlaps", { count: overlaps, n: formatInt(overlaps, l) }) : null]
              .filter((x) => x !== null)
              .join(" · ")}
          </span>
        )}
        {!folded && view !== null && view.undated > 0 && (
          <span className="ft-sub" data-testid="ft-undated">
            {t("frag-timeline-undated", { count: view.undated, n: formatInt(view.undated, l) })}
          </span>
        )}
        {!folded && value !== null && value.aggregates.length > 0 && <span className="ft-sub">{t("frag-timeline-aggregated", { n: formatInt(MAX_TIMELINE_BLOCKS, l) })}</span>}
        <span className="ft-spacer" />
        {!folded &&
          legend.map(([k, cls]) => (
            <span key={k} className="ft-legend">
              <span aria-hidden="true" className={`ft-sw ${cls}`} />
              {t(`frag-timeline-leg-${k}`)}
            </span>
          ))}
      </div>
      {!folded &&
        (current !== null && current.error !== null ? (
          <p className="ft-status" role="status">
            {t("frag-timeline-error", { reason: failureText(current.error).message })}
          </p>
        ) : view === null ? (
          <p className="ft-status">{t("frag-timeline-loading")}</p>
        ) : view.blocks.length === 0 && view.aggs.length === 0 ? (
          <p className="ft-status">{t("frag-timeline-none")}</p>
        ) : (
          <div className="ft-body">
            <div className="ft-labels" aria-hidden="true">
              <span className="ft-lab ft-lab--seg" />
              <span className="ft-lab ft-lab--sidx">sidx</span>
              <span className="ft-lab ft-lab--track">{view.track === null ? "" : t("frag-timeline-track", { id: view.track })}</span>
              <span className="ft-lab ft-lab--emsg">emsg</span>
            </div>
            <div role="group" aria-label={t("frag-timeline-alt")} className="ft-plot">
              {view.segments.map((s) => (
                <span key={`s${s.segment}`} className={s.segment === selected ? "ft-seg ft-seg--sel" : "ft-seg"} style={{ left: `${s.x}%`, width: `${s.w}%` }}>
                  <span className="ft-seg-label mono" data-testid="ft-seg">
                    {s.w >= 2 ? formatInt(s.segment, l) : ""}
                  </span>
                </span>
              ))}
              {view.blocks.map(({ b, x, w }) => {
                const recon = b.reconstructed;
                const tip = [
                  b.segment === null ? null : t("frag-timeline-seg-tip", { seg: formatInt(b.segment, l) }),
                  t("frag-timeline-frag-tip", {
                    frag: formatInt(b.fragment, l),
                    start: b.tfdt_s === null ? "—" : timecode(b.tfdt_s),
                    dur: b.duration_s === null ? "—" : seconds(b.duration_s, l),
                  }),
                  recon ? t("frag-timeline-recon") : null,
                ]
                  .filter((x) => x !== null)
                  .join(" · ");
                const cls = ["ft-frag", recon ? "ft-frag--recon" : null, rowOf(b) === selected ? "ft-frag--sel" : null].filter((c) => c !== null).join(" ");
                return (
                  <button
                    key={`f${b.fragment}`}
                    type="button"
                    tabIndex={-1}
                    className={cls}
                    style={{ left: `${x}%`, width: `${w}%` }}
                    title={tip}
                    aria-label={tip}
                    data-testid="ft-frag"
                    data-segment={b.segment ?? undefined}
                    data-fragment={b.fragment}
                    onClick={() => onPick(rowOf(b))}
                  />
                );
              })}
              {view.aggs.map(({ a, x, w }, i) => (
                <span
                  key={`a${i}`}
                  className={a.gaps + a.overlaps > 0 ? "ft-agg ft-agg--fault" : "ft-agg"}
                  style={{ left: `${x}%`, width: `${w}%` }}
                  data-testid="ft-agg"
                  title={t("frag-timeline-agg-tip", {
                    n: formatInt(a.fragments, l),
                    from: timecode(a.from_s),
                    to: timecode(a.to_s),
                    gaps: formatInt(a.gaps, l),
                    overlaps: formatInt(a.overlaps, l),
                    emsg: formatInt(a.emsg, l),
                  })}
                />
              ))}
              {view.blocks.map(({ b, x }) =>
                b.sidx ? <span key={`x${b.fragment}`} className="ft-sidx" style={{ left: `${x}%` }} data-testid="ft-sidx" title={t("frag-timeline-sidx")} /> : null,
              )}
              {view.blocks.map(({ b, x }) =>
                b.rap ? <span key={`r${b.fragment}`} className="ft-rap" style={{ left: `${x}%` }} data-testid="ft-rap" title={t("frag-timeline-rap")} /> : null,
              )}
              {view.blocks.map(({ b, x }) => {
                const f = fault(b.gap_s);
                if (f === null || b.gap_s === null) return null;
                return (
                  <span
                    key={`g${b.fragment}`}
                    className={`ft-gap ft-gap--${f}`}
                    style={{ left: `${x}%` }}
                    data-testid="ft-gap"
                    data-segment={b.segment ?? undefined}
                    data-fragment={b.fragment}
                    title={t(f === "gap" ? "frag-timeline-gap-tip" : "frag-timeline-overlap-tip", { ms: ms(b.gap_s), frag: formatInt(b.fragment, l) })}
                  />
                );
              })}
              {view.blocks.map(({ b, x }) => {
                if (b.emsg === 0) return null;
                const label = t("frag-timeline-emsg", { count: b.emsg, n: formatInt(b.emsg, l) });
                return (
                  <svg key={`e${b.fragment}`} role="img" aria-label={label} className="ft-emsg" style={{ left: `${x}%` }} data-testid="ft-emsg" width="10" height="10" viewBox="0 0 12 12">
                    <title>{label}</title>
                    <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
                  </svg>
                );
              })}
            </div>
          </div>
        ))}
    </div>
  );
}

interface Geometry {
  blocks: { b: FragmentBlock; x: number; w: number }[];
  aggs: { a: Timeline["aggregates"][number]; x: number; w: number }[];
  segments: { segment: number; x: number; w: number }[];
  count: number;
  gaps: number;
  overlaps: number;
  track: number | null;
  /** Fragments sans `tfdt` : comptés, non placés. */
  undated: number;
  /** Placés dans la présentation (DASH). */
  presented: boolean;
}

/** Place d'un fragment sur la frise. */
const startOf = (b: FragmentBlock): number => b.start_s ?? b.tfdt_s ?? 0;

/** Placement en % de la fenêtre couverte (du 1er fragment à la fin du dernier fragment ou agrégat). */
function geometry(v: Timeline): Geometry {
  const dated = v.blocks.filter((b) => b.tfdt_s !== null);
  let lo = Infinity;
  let hi = -Infinity;
  for (const b of dated) {
    const s = startOf(b);
    lo = Math.min(lo, s);
    hi = Math.max(hi, s + Math.max(0, b.duration_s ?? 0));
  }
  for (const a of v.aggregates) {
    lo = Math.min(lo, a.from_s);
    hi = Math.max(hi, a.to_s);
  }
  const span = hi > lo ? hi - lo : 1;
  const X = (s: number): number => ((s - lo) / span) * 100;
  const blocks = dated.map((b) => ({ b, x: X(startOf(b)), w: (Math.max(0, b.duration_s ?? 0) / span) * 100 }));
  const aggs = v.aggregates.map((a) => ({ a, x: X(a.from_s), w: ((a.to_s - a.from_s) / span) * 100 }));
  // Segments : suites de fragments du même segment.
  const segments: Geometry["segments"] = [];
  for (const { b, x, w } of blocks) {
    if (b.segment === null) continue;
    const last = segments.at(-1);
    if (last !== undefined && last.segment === b.segment) {
      last.w = Math.max(last.w, x + w - last.x);
    } else {
      segments.push({ segment: b.segment, x, w });
    }
  }
  let gaps = 0;
  let overlaps = 0;
  for (const b of v.blocks) {
    const f = fault(b.gap_s);
    if (f === "gap") gaps++;
    else if (f === "overlap") overlaps++;
  }
  for (const a of v.aggregates) {
    gaps += a.gaps;
    overlaps += a.overlaps;
  }
  return { blocks, aggs, segments, count: v.blocks.length + v.aggregates.reduce((n, a) => n + a.fragments, 0), gaps, overlaps, track: v.blocks[0]?.track ?? null, undated: v.blocks.length - dated.length, presented: v.blocks.some((b) => b.start_s != null) };
}
