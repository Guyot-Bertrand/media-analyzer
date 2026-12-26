// Sous-onglet « Alignement des segments » d'un MPD (DASH.CHECK.06) : une frise par Period, ses
// Representation groupées par AdaptationSet et comparées à la base de leur groupe (`bases`). Chaque
// AdaptationSet a sa règle, bornée à ses segments ; une case par segment que la Representation a
// (`places`), nommée par son propre `$Number$` ou `$Time$` (la clé `seq` n'est jamais montrée).
// Une Representation seule dans son AdaptationSet n'est comparée à rien (« — ») ; une
// Representation sans mesure est listée à part, jamais dite « aligné ». Lue par pages de 200.
import type { AlignmentRow, SegmentPlace, SessionId, VariantSummaryRow } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { periodInfo, periodLabel, setLabel } from "../StructureTree/dash";
import { Tooltip } from "../Tooltip/Tooltip";
import { useToleranceText, useVariantName } from "./AlignmentView";
import { dashNumber, signedMs, timecode } from "./format";
import { PAGE, useOttVersion } from "./paged";

/** Segment de la colonne `c` à la ligne `r` ; `null` : la Representation n'en a pas à ce rang. */
const placeOf = (r: AlignmentRow, c: number): SegmentPlace | null => r.places?.[c] ?? null;

/** Largeur d'une case : 44 px, ou de quoi écrire le plus long numéro (10 px, chasse fixe). */
function cellWidth(names: readonly string[]): string {
  const longest = names.reduce((w, x) => Math.max(w, x.length), 0);
  return `max(44px, ${longest * 6 + 8}px)`;
}

export function DashAlignmentView({ session, onTotal }: { session: SessionId; onTotal?: (n: number) => void }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const version = useOttVersion();
  const label = useVariantName();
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
  const n = (v: number): string => formatInt(v, l);
  const variants = summary?.variants ?? [];
  const rowOf = (v: number): VariantSummaryRow | undefined => variants.find((r) => r.variant === v);
  const name = (v: number): string => rowOf(v)?.dash?.rep_id ?? label(variants, v);
  const tolerance = tolText(value.tolerance_ms);
  const rows = value.rows;
  const bases = value.bases ?? [];
  /** Base de la colonne `c`, si une autre colonne lui est comparée. */
  const baseOf = (c: number): number | null => {
    const b = bases[c];
    return b === undefined || bases.filter((x) => x === b).length < 2 ? null : b;
  };
  const misalignedOf = (c: number): number =>
    Math.max(rowOf(value.variants[c] ?? -1)?.misaligned ?? 0, rows.filter((r) => r.out_of_tolerance[c] === true).length);
  const outCount = value.variants.reduce((acc, _v, c) => acc + misalignedOf(c), 0);

  const periods = [...new Set(rows.map((r) => r.period ?? 0))];
  const columns = value.variants.map((v, c) => ({ v, c, place: rowOf(v)?.dash ?? null }));
  /** Colonnes d'une Period : celles de ses Representation (à défaut de synthèse, celles qu'elle mesure). */
  const columnsOf = (period: number): typeof columns => {
    const own = rows.filter((r) => (r.period ?? 0) === period);
    return columns.filter(({ c, place }) => (place === null ? own.some((r) => (r.starts_s[c] ?? null) !== null) : place.period === period));
  };
  // Sans aucune mesure : injoignables, index à lire, ou pas encore mesurées. Sur plusieurs pages, la
  // page lue ne le dit que des Representation sans colonne.
  const whole = value.total <= rows.length;
  const measured = (v: number): boolean => {
    const c = value.variants.indexOf(v);
    return c >= 0 && (!whole || rows.some((r) => (r.starts_s[c] ?? null) !== null));
  };
  const others = variants.filter((v) => !measured(v.variant));
  const hidden = new Set(others.map((v) => v.variant));

  const cellTip = (r: AlignmentRow, c: number, variant: string): string => {
    const segment = dashNumber(placeOf(r, c) ?? {}) ?? "—";
    const start = r.starts_s[c] ?? null;
    const offset = r.offsets_ms[c] ?? null;
    const base = baseOf(c);
    if (start === null) return t("al-dash-cell-none-tip", { segment, variant });
    if (r.out_of_tolerance[c] === true && offset !== null && base !== null) {
      return t("al-dash-cell-out-tip", { segment, variant, offset: signedMs(offset, l), base: name(base), tolerance });
    }
    return t("al-dash-cell-tip", { segment, variant, start: timecode(start), offset: offset === null || base === null ? "—" : signedMs(offset, l) });
  };

  const track = ({ v, c }: { v: number; c: number }, own: readonly AlignmentRow[]): JSX.Element[] => {
    const variant = name(v);
    const base = baseOf(c);
    const isBase = base === v;
    const misaligned = isBase || base === null ? 0 : misalignedOf(c);
    const worst = own.reduce<AlignmentRow | null>((w, r) => {
      if (r.out_of_tolerance[c] !== true) return w;
      return w === null || Math.abs(r.offsets_ms[c] ?? 0) > Math.abs(w.offsets_ms[c] ?? 0) ? r : w;
    }, null);
    // Aucun écart lu (base pas mesurée) : rien ne dit « aligné ».
    const compared = misaligned > 0 || own.some((r) => (r.offsets_ms[c] ?? null) !== null);
    const led = misaligned > 0 ? "err" : "ok";
    return [
      <span key={`l${v}`} className="al-label" data-testid="al-track" data-variant={v} data-base={isBase || undefined}>
        <span className="al-label-name">
          {variant}
          {base !== null && compared && <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />}
        </span>
        {isBase && (
          <span className="al-label-sub">
            <span className="al-base-mark" data-testid="al-base-mark">
              {t("al-base-mark")}
            </span>
          </span>
        )}
      </span>,
      ...own.map((r) => {
        if (placeOf(r, c) === null) return <span key={`${v}:${r.seq}`} />;
        const out = r.out_of_tolerance[c] === true;
        const none = (r.starts_s[c] ?? null) === null;
        const cls = ["al-cell", out ? "al-out" : "", none ? "al-missing" : "", r.reconstructed ? "al-reconstructed" : ""].filter((x) => x !== "").join(" ");
        const tip = cellTip(r, c, variant);
        return (
          <Tooltip key={`${v}:${r.seq}`} content={tip}>
            <span className={cls} role="img" aria-label={tip} data-testid="al-cell" data-variant={v} data-out={out || undefined}>
              {out && (r.offsets_ms[c] ?? null) !== null ? signedMs(r.offsets_ms[c] ?? 0, l) : ""}
            </span>
          </Tooltip>
        );
      }),
      <span key={`m${v}`} className={misaligned === 0 ? "al-max" : "al-max al-max-out"} data-testid="al-max" data-variant={v}>
        {isBase || base === null
          ? "—"
          : worst !== null
            ? `${signedMs(worst.offsets_ms[c] ?? 0, l)} · ${dashNumber(placeOf(worst, c) ?? {}) ?? "—"}`
            : misaligned > 0
              ? t("al-out-elsewhere", { n: misaligned, count: n(misaligned) })
              : t(compared ? "al-aligned" : "vs-align-none")}
      </span>,
    ];
  };

  // Aucune Representation comparée à une autre : ni « aucun décalage », ni LED verte.
  const anyCompared = outCount > 0 || value.variants.some((v, c) => baseOf(c) !== null && baseOf(c) !== v && rows.some((r) => (r.offsets_ms[c] ?? null) !== null));
  const led = outCount > 0 ? "err" : "ok";
  const move = (to: number): void => setPage({ session, from: to });
  return (
    <div className="al" data-testid="al-view">
      <div role="toolbar" aria-label={t("al-toolbar")} className="sg-toolbar">
        <span className="sg-toolbar-title">{t("al-title")}</span>
        <Tooltip content={t("al-tolerance-tip")}>
          <span className="al-fact" tabIndex={0}>
            {t("al-tolerance")} <strong>{tolerance}</strong>
          </span>
        </Tooltip>
        <span className="sg-hint">{t("al-dash-hint")}</span>
        <span className="sg-spacer" />
        {rows.length > 0 && (
          <span className="al-fact" data-testid="al-summary">
            {anyCompared ? (
              <>
                <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
                {t(summary === null ? "al-out-count-page" : "al-out-count", { n: outCount, count: n(outCount) })}
              </>
            ) : (
              t("al-dash-nothing")
            )}
          </span>
        )}
        {value.total > PAGE && (
          <span className="al-pager">
            <button
              type="button"
              className="sg-button"
              data-testid="al-prev"
              aria-disabled={from === 0 || undefined}
              onClick={() => {
                if (from > 0) move(Math.max(0, from - PAGE));
              }}
            >
              {t("al-dash-prev")}
            </button>
            <span className="mono">{t("al-range", { first: n(from + 1), last: n(Math.min(value.total, from + PAGE)), total: n(value.total) })}</span>
            <button
              type="button"
              className="sg-button"
              data-testid="al-next"
              aria-disabled={from + PAGE >= value.total || undefined}
              onClick={() => {
                if (from + PAGE < value.total) move(from + PAGE);
              }}
            >
              {t("al-dash-next")}
            </button>
          </span>
        )}
      </div>
      <div className="al-body">
        {rows.length === 0 && <p className="al-empty">{t("al-dash-none")}</p>}
        {periods.map((period) => {
          const own = rows.filter((r) => (r.period ?? 0) === period);
          const cols = columnsOf(period).filter(({ v }) => !hidden.has(v));
          const info = summary?.periods?.find((p) => p.period === period) ?? null;
          const sets = [...new Set(cols.map(({ place }) => place?.aset ?? null))];
          return (
            <section key={period} className="al-period" data-testid="al-period" data-period={period}>
              <h3 className="al-period-head">
                {periodLabel({ period, id: info?.id ?? null })}
                {info !== null && <span className="al-period-info">{periodInfo(info, t)}</span>}
              </h3>
              {sets.map((aset) => {
                const set = summary?.sets?.find((s) => s.period === period && s.aset === aset);
                const members = cols.filter(({ place }) => (place?.aset ?? null) === aset);
                // Règle : numéros de la base du groupe, à défaut ceux de la première qui a ce segment.
                const order = [...members].sort((a, b) => Number(bases[b.c] === b.v) - Number(bases[a.c] === a.v));
                const ruled = own.flatMap((r) => {
                  const at = order.map(({ c }) => placeOf(r, c)).find((x) => x !== null);
                  return at === undefined ? [] : [{ r, name: dashNumber(at) ?? "—" }];
                });
                return (
                  <div
                    key={aset}
                    className="al-grid"
                    data-testid="al-set"
                    style={{ gridTemplateColumns: `var(--al-label-w) repeat(${ruled.length}, ${cellWidth(ruled.map((x) => x.name))}) var(--al-max-w)` }}
                  >
                    {set !== undefined && <span className="al-set">{setLabel(set, t)}</span>}
                    <span className="al-corner" />
                    {ruled.map(({ r, name: at }) => (
                      <span key={r.seq} className="al-ruler mono" data-testid="al-ruler" aria-hidden="true">
                        {at}
                      </span>
                    ))}
                    <span className="al-corner" />
                    {members.flatMap((x) => track(x, ruled.map(({ r }) => r)))}
                  </div>
                );
              })}
            </section>
          );
        })}
        {others.length > 0 && (
          <ul className="al-others">
            {others.map((v) => (
              <li key={v.variant} data-testid="al-other">
                <strong>{name(v.variant)}</strong>
                {" — "}
                {t(v.error !== null ? "al-dash-unreachable" : v.dash?.index_pending === true ? "tree-dash-segments-pending" : v.dash?.index_failed === true ? "al-dash-index-failed" : "al-unmeasured")}
              </li>
            ))}
          </ul>
        )}
        {rows.length > 0 && (
          <div className="al-legend">
            <span>
              <span className="al-swatch al-cell" aria-hidden="true" />
              {t("al-legend-boundary")}
            </span>
            <span>
              <span className="al-swatch al-cell al-out" aria-hidden="true" />
              {t("al-legend-out")}
            </span>
            {rows.some((r) => r.reconstructed) && (
              <span>
                <span className="al-swatch al-cell al-reconstructed" aria-hidden="true" />
                {t("al-legend-reconstructed")}
              </span>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
