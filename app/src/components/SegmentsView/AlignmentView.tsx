// Sous-onglet « Alignement des segments » (AlignmentView.dc.html, HLS.CHECK.07) : une frise par
// variante vidéo (une colonne par playlist distincte), une case par séquence, alignées sur la
// variante de base ; les débuts hors tolérance sont en rouge, l'écart à la variante de base en
// infobulle. Séquences lues par pages de 200 (`segment_alignment`). N'a rien à voir avec
// l'alignement des pistes d'un programme sur une image.
import type { AlignmentRow, SessionId, VariantSummaryRow } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { NBSP, signedMs, timecode } from "./format";
import { PAGE, useOttVersion } from "./paged";

/** Libellé d'une variante : celui du moteur, sinon son numéro. */
export function useVariantName(): (variants: readonly VariantSummaryRow[], v: number) => string {
  const t = useT();
  return (variants, v) => {
    const row = variants.find((r) => r.variant === v);
    return row !== undefined && row.label !== "" ? row.label : t("tree-variant", { number: v });
  };
}

/** Tolérance en vigueur : « automatique » (0) ou « 40 ms ». */
export function useToleranceText(): (ms: number) => string {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  return (ms) => (ms === 0 ? t("al-tolerance-auto") : `${formatInt(ms, l)}${NBSP}ms`);
}

export function AlignmentView({ session, onTotal }: { session: SessionId; onTotal?: (n: number) => void }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const version = useOttVersion();
  const name = useVariantName();
  const tolText = useToleranceText();
  const [page, setPage] = useState<{ session: SessionId; from: number }>({ session, from: 0 });
  const from = page.session === session ? page.from : 0;
  const [attempt, setAttempt] = useState(0);
  const q = useEngineQuery("segment_alignment", { session, from, count: PAGE }, { version, attempt });
  const summary = valueOf(useEngineQuery("variants", { session }, { version }));
  const value = valueOf(q);
  const total = value?.total ?? null;
  useEffect(() => {
    if (total !== null) onTotal?.(total);
  }, [total, onTotal]);

  if (value === null) {
    return q.status === "error" ? <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} /> : <LoadingState />;
  }
  const variants = summary?.variants ?? [];
  const baseName = name(variants, value.base);
  const tolerance = tolText(value.tolerance_ms);
  const rows = value.rows;
  const n = (v: number): string => formatInt(v, l);
  const pageOut = rows.reduce((acc, r) => acc + r.out_of_tolerance.filter(Boolean).length, 0);
  /** Segments hors tolérance de la colonne `c` sur toute la table (total du moteur, sinon la page). */
  const misalignedOf = (c: number): number => {
    const v = value.variants[c];
    const total = summary?.variants.find((r) => r.variant === v)?.misaligned ?? 0;
    return Math.max(total, rows.filter((r) => r.out_of_tolerance[c] === true).length);
  };
  // Total sur toute la table quand la synthèse est lue ; sinon, dit « sur cette page ».
  const outCount = summary === null ? pageOut : value.variants.reduce((acc, _v, c) => acc + misalignedOf(c), 0);
  // Variantes sans colonne : injoignables, ou pas encore mesurées.
  const columned = new Set(value.variants.flatMap((v, c) => [v, ...(value.shared[c] ?? [])]));
  const others = variants.filter((v) => !columned.has(v.variant));

  const cellTip = (r: AlignmentRow, c: number, variant: string): string => {
    const start = r.starts_s[c] ?? null;
    const offset = r.offsets_ms[c] ?? null;
    if (start === null) return t("al-cell-none-tip", { seq: n(r.seq), variant });
    if (r.out_of_tolerance[c] === true && offset !== null) {
      return t("al-cell-out-tip", { seq: n(r.seq), variant, offset: signedMs(offset, l), base: baseName, tolerance });
    }
    return t("al-cell-tip", { seq: n(r.seq), variant, start: timecode(start), offset: offset === null ? "—" : signedMs(offset, l) });
  };

  const last = rows.length === 0 ? null : rows[rows.length - 1];
  const seqSpan = last === null || last === undefined || rows[0] === undefined ? "—" : `${n(rows[0].seq)}–${n(last.seq)}`;
  return (
    <div className="al" data-testid="al-view">
      <div role="toolbar" aria-label={t("al-toolbar")} className="sg-toolbar">
        <span className="sg-toolbar-title">{t("al-title")}</span>
        <Tooltip content={t("al-base-tip")}>
          <span className="al-fact" data-testid="al-base" tabIndex={0}>
            {t("al-base")} <strong>{baseName}</strong>
          </span>
        </Tooltip>
        <Tooltip content={t("al-tolerance-tip")}>
          <span className="al-fact" tabIndex={0}>
            {t("al-tolerance")} <strong>{tolerance}</strong>
          </span>
        </Tooltip>
        <span className="al-fact">
          {t("al-window")} <strong className="mono">{seqSpan}</strong>
        </span>
        <span className="sg-spacer" />
        <span className="al-fact" data-testid="al-summary">
          <Led state={outCount > 0 ? "err" : "ok"} size={11} label={t(LED_LABEL_IDS[outCount > 0 ? "err" : "ok"])} />
          {t(summary === null ? "al-out-count-page" : "al-out-count", { n: outCount, count: n(outCount) })}
        </span>
        {value.total > PAGE && (
          <span className="al-pager">
            <button
              type="button"
              className="sg-button"
              data-testid="al-prev"
              aria-disabled={from === 0 || undefined}
              onClick={() => {
                if (from > 0) setPage({ session, from: Math.max(0, from - PAGE) });
              }}
            >
              {t("al-prev")}
            </button>
            <span className="mono">{t("al-range", { first: n(from + 1), last: n(Math.min(value.total, from + PAGE)), total: n(value.total) })}</span>
            <button
              type="button"
              className="sg-button"
              data-testid="al-next"
              aria-disabled={from + PAGE >= value.total || undefined}
              onClick={() => {
                if (from + PAGE < value.total) setPage({ session, from: from + PAGE });
              }}
            >
              {t("al-next")}
            </button>
          </span>
        )}
      </div>
      {rows.length === 0 ? (
        <div className="al-empty">{t("al-none")}</div>
      ) : (
        <div className="al-body">
          <div className="al-grid" style={{ gridTemplateColumns: `var(--al-label-w) repeat(${rows.length}, var(--al-cell-w)) var(--al-max-w)` }}>
            <span className="al-corner" />
            {rows.map((r) => (
              <span key={r.seq} className="al-ruler mono" aria-hidden="true">
                {n(r.seq)}
              </span>
            ))}
            <span className="al-corner" />
            {value.variants.map((v, c) => {
              const variant = name(variants, v);
              const shared = (value.shared[c] ?? []).map((s) => name(variants, s));
              const isBase = v === value.base;
              const outs = rows.filter((r) => r.out_of_tolerance[c] === true);
              const misaligned = isBase ? 0 : misalignedOf(c);
              const worst = outs.reduce<AlignmentRow | null>((w, r) => {
                const o = Math.abs(r.offsets_ms[c] ?? 0);
                return w === null || o > Math.abs(w.offsets_ms[c] ?? 0) ? r : w;
              }, null);
              return [
                <span key={`l${v}`} className="al-label" data-testid="al-track" data-variant={v} data-base={isBase || undefined}>
                  <span className="al-label-name">
                    {variant}
                    <Led state={misaligned > 0 ? "err" : "ok"} size={11} label={t(LED_LABEL_IDS[misaligned > 0 ? "err" : "ok"])} />
                  </span>
                  <span className="al-label-sub">
                    {isBase && (
                      <span className="al-base-mark" data-testid="al-base-mark">
                        {t("al-base-mark")}
                      </span>
                    )}
                    {shared.length > 0 && t("al-shared", { variants: shared.join(", ") })}
                  </span>
                </span>,
                ...rows.map((r) => {
                  const out = r.out_of_tolerance[c] === true;
                  const none = (r.starts_s[c] ?? null) === null;
                  const cls = ["al-cell", out ? "al-out" : "", none ? "al-missing" : "", r.reconstructed ? "al-reconstructed" : ""]
                    .filter((x) => x !== "")
                    .join(" ");
                  const tip = cellTip(r, c, variant);
                  return (
                    <Tooltip key={`${v}:${r.seq}`} content={tip}>
                      <span className={cls} role="img" aria-label={tip} data-testid="al-cell" data-variant={v} data-seq={r.seq} data-out={out || undefined}>
                        {out && (r.offsets_ms[c] ?? null) !== null ? signedMs(r.offsets_ms[c] ?? 0, l) : ""}
                      </span>
                    </Tooltip>
                  );
                }),
                <span key={`m${v}`} className={misaligned === 0 ? "al-max" : "al-max al-max-out"} data-testid="al-max">
                  {isBase
                    ? "—"
                    : worst !== null
                      ? `${signedMs(worst.offsets_ms[c] ?? 0, l)} · ${n(worst.seq)}`
                      : misaligned > 0
                        ? t("al-out-elsewhere", { n: misaligned, count: n(misaligned) })
                        : t("al-aligned")}
                </span>,
              ];
            })}
          </div>
          {others.length > 0 && (
            <ul className="al-others">
              {others.map((v) => (
                <li key={v.variant} data-testid="al-other">
                  <strong>{name(variants, v.variant)}</strong>
                  {" — "}
                  {v.error !== null ? t("al-unreachable") : t("al-unmeasured")}
                </li>
              ))}
            </ul>
          )}
          <div className="al-legend">
            <span>
              <span className="al-swatch al-cell" aria-hidden="true" />
              {t("al-legend-boundary")}
            </span>
            <span>
              <span className="al-swatch al-cell al-out" aria-hidden="true" />
              {t("al-legend-out")}
            </span>
            <span>
              <span className="al-swatch al-cell al-reconstructed" aria-hidden="true" />
              {t("al-legend-reconstructed")}
            </span>
          </div>
        </div>
      )}
    </div>
  );
}
