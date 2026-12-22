// Onglet Variantes (VariantsSummary.dc.html, HANDOFF Q1 et Q5, UI.SEG.TAB.01) : synthèse des
// variantes et rendus du manifeste, une ligne chacun (état, nom, débit, résolution, codecs,
// segments, mini-frise de l'alignement des segments, chiffrement, action). « Analyser » passe par
// le store (`analyzeVariant`), comme l'arbre : même attente de la reconstitution (« Annuler »,
// `cancelVariant`), même refus dit. Une variante injoignable n'a pas de bouton ; la variante
// analysée est marquée. Ouvert par défaut tant qu'aucune variante n'est analysée.
import type { AlignmentPage, RenditionSummaryRow, VariantSummaryRow } from "@contract";
import { useEffect, useRef, useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { formatInt, formatTrimmed } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { analysisPending, cancellable, pendingVariant, waitingRequest, type VariantTarget } from "../../store/app";
import { useApp, useAppStore } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { hideUserinfo, stripUserinfo } from "../OpenUrlDialog/url";
import { LED_OF_STATE, durationLabel } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { useToleranceText, useVariantName } from "../SegmentsView/AlignmentView";
import { NBSP, signedMs } from "../SegmentsView/format";
import { PAGE, useOttVersion } from "../SegmentsView/paged";
import { useMissingReason } from "../SegmentsView/SegmentTable";
import "./VariantsSummary.css";

/** Cases au plus d'une mini-frise. */
export const STRIP_CELLS = 24;

/** Case d'une mini-frise : séquences couvertes et pire écart hors tolérance. */
export interface StripCell {
  first: number;
  last: number;
  out: { seq: number; offset: number } | null;
}

/**
 * Mini-frise de la colonne `c` de l'alignement : les séquences de la fenêtre listée (toutes s'il
 * n'y en a pas), regroupées en `STRIP_CELLS` cases au plus ; une case est hors tolérance si une de
 * ses séquences l'est (son pire écart est gardé).
 */
export function stripOf(page: AlignmentPage, c: number): StripCell[] {
  const rows = stripRows(page);
  const per = Math.max(1, Math.ceil(rows.length / STRIP_CELLS));
  const out: StripCell[] = [];
  for (let i = 0; i < rows.length; i += per) {
    const chunk = rows.slice(i, i + per);
    let worst: StripCell["out"] = null;
    for (const r of chunk) {
      const o = r.offsets_ms[c] ?? null;
      if (r.out_of_tolerance[c] === true && o !== null && (worst === null || Math.abs(o) > Math.abs(worst.offset))) {
        worst = { seq: r.seq, offset: o };
      }
    }
    const a = chunk[0];
    const b = chunk[chunk.length - 1];
    if (a !== undefined && b !== undefined) out.push({ first: a.seq, last: b.seq, out: worst });
  }
  return out;
}

/** Séquences de la mini-frise : la fenêtre listée de la page lue, toutes s'il n'y en a pas. */
function stripRows(page: AlignmentPage): AlignmentPage["rows"] {
  const listed = page.rows.filter((r) => !r.reconstructed);
  return listed.length > 0 ? listed : page.rows;
}

/**
 * Séquences couvertes par la mini-frise quand elle ne les montre pas toutes (`null` : toutes) :
 * l'état d'une ligne vient alors du total du moteur (`misaligned`), jamais de la frise seule.
 */
export function stripCoverage(page: AlignmentPage): { first: number; last: number; total: number } | null {
  const rows = stripRows(page);
  const a = rows[0];
  const b = rows[rows.length - 1];
  if (a === undefined || b === undefined || rows.length >= page.total) return null;
  return { first: a.seq, last: b.seq, total: page.total };
}

/** Colonne de l'alignement d'une variante (elle, ou la playlist qu'elle partage) ; `null` sans mesure. */
export function columnOf(page: AlignmentPage, variant: number): number | null {
  const c = page.variants.findIndex((v, i) => v === variant || (page.shared[i] ?? []).includes(variant));
  return c < 0 ? null : c;
}

/** Débit d'une variante : « 6 Mb/s », « 800 kb/s » (unités normatives). */
function rateLabel(bits: number, l: "fr" | "en"): string {
  return bits >= 1_000_000 ? `${formatTrimmed(bits / 1_000_000, l)}${NBSP}Mb/s` : `${formatInt(Math.round(bits / 1000), l)}${NBSP}kb/s`;
}

/** Cible analysée de la synthèse (l'annulation y revient) : variante, sinon rendu. */
function analyzedTarget(variants: readonly VariantSummaryRow[], renditions: readonly RenditionSummaryRow[]): VariantTarget | null {
  const v = variants.find((r) => r.analyzed);
  if (v !== undefined) return { kind: "variant", index: v.variant };
  const r = renditions.find((x) => x.analyzed);
  return r === undefined ? null : { kind: "rendition", index: r.rendition };
}

function MiniStrip({
  cells,
  base,
  label,
  misaligned,
  partial,
}: {
  cells: StripCell[];
  base: boolean;
  label: string;
  /** Segments hors tolérance de la variante, sur toute la table (total du moteur). */
  misaligned: number;
  /** Texte de la couverture partielle de la frise, `null` si elle montre toutes les séquences. */
  partial: string | null;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const worst = cells.reduce<StripCell["out"]>((w, c) => (c.out !== null && (w === null || Math.abs(c.out.offset) > Math.abs(w.offset)) ? c.out : w), null);
  // État : le total du moteur ; la frise peut n'en montrer qu'une partie.
  const total = Math.max(misaligned, cells.filter((c) => c.out !== null).length);
  const bad = !base && total > 0;
  const text = base
    ? t("vs-align-base")
    : total === 0
      ? t("vs-align-ok")
      : worst === null
        ? t("vs-align-out", { count: formatInt(total, l) })
        : `${signedMs(worst.offset, l)} · ${formatInt(worst.seq, l)}`;
  const main = base
    ? t("vs-align-base-tip")
    : total === 0
      ? t("vs-align-ok-tip", { variant: label })
      : worst === null
        ? t("vs-align-out-far-tip", { variant: label, n: total })
        : t("vs-align-out-tip", { variant: label, n: total, seq: formatInt(worst.seq, l), offset: signedMs(worst.offset, l) });
  const tip = partial === null ? main : `${main} — ${partial}`;
  return (
    <Tooltip content={tip}>
      <span className="vs-align" tabIndex={0} data-testid="vs-strip" aria-label={tip}>
        <span className="vs-strip" aria-hidden="true">
          {cells.map((c) => (
            <span key={c.first} className={c.out === null ? "vs-strip-cell" : "vs-strip-cell vs-strip-out"} data-testid="vs-strip-cell" data-out={c.out !== null || undefined} data-seq={c.first} />
          ))}
        </span>
        <span className={bad ? "vs-align-text vs-align-bad" : "vs-align-text"} data-testid="vs-strip-text" data-bad={bad || undefined}>
          {text}
        </span>
      </span>
    </Tooltip>
  );
}

export function VariantsSummary({
  compact = false,
  onAnalyze,
}: {
  compact?: boolean;
  /** Analyse lancée depuis la synthèse : la coque garde l'onglet Variantes actif (Ruling 29). */
  onAnalyze?: () => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const failureText = useFailureText();
  const reason = useMissingReason();
  const name = useVariantName();
  const tolText = useToleranceText();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  // Session d'une variante qui attend sa reconstitution : le moteur sert les requêtes du manifeste.
  const waiting = useApp((s) => analysisPending(s) && s.session?.state === "opening");
  const session = (ready || waiting) && sessionId !== null ? sessionId : null;
  const pending = useApp(pendingVariant);
  const busy = useApp(analysisPending);
  const canCancel = useApp(cancellable);
  const owner = useApp((s) => waitingRequest(s)?.from ?? s.sessionId);
  const file = useApp((s) => s.session?.file ?? null);
  const version = useOttVersion();
  const [attempt, setAttempt] = useState(0);
  // Relue au passage à prêt : la variante analysée n'est dite qu'une fois la session prête.
  const q = useEngineQuery("variants", session === null ? null : { session }, { version: `${version}|${ready ? 1 : 0}`, attempt });
  const align = valueOf(useEngineQuery("segment_alignment", session === null ? null : { session, from: 0, count: PAGE }, { version }));
  const summary = valueOf(q);
  const [notice, setNotice] = useState<{ owner: number | null; text: string } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  /**
   * Focus à rendre après une action, une fois la ligne redessinée : « Annuler » pendant l'attente ;
   * l'attente finie (`settle`), la ligne de la variante analysée, sinon le bouton « Analyser » de la
   * variante demandée, sinon la synthèse ; après un refus, le bouton « Analyser ».
   */
  const focusWanted = useRef<{ what: "cancel" | "settle" | "analyze"; variant: number } | null>(null);
  const settled = q.status === "ready" && !busy;
  // Remonté pendant une attente (la vue disparaît le temps que l'arbre de la session ouverte
  // arrive) avec le focus perdu : l'intention est reprise de la demande en cours du store.
  useEffect(() => {
    const s = store.getState();
    const r = waitingRequest(s);
    if (r === null || focusWanted.current !== null) return;
    const lost = document.activeElement === null || document.activeElement === document.body;
    if (!lost) return;
    const variant = r.kind === "return" && r.previous?.kind === "variant" ? r.previous.index : r.variant;
    if (variant !== null) focusWanted.current = { what: r.kind === "analysis" ? "cancel" : "settle", variant };
  }, [store]);
  useEffect(() => {
    const want = focusWanted.current;
    const el = root.current;
    if (want === null || el === null) return;
    const button = `[data-testid="vs-analyze"][data-variant="${want.variant}"]`;
    if (want.what === "analyze") {
      const target = el.querySelector<HTMLElement>(button);
      if (target !== null) {
        target.focus();
        focusWanted.current = null;
      }
      return;
    }
    if (want.what === "cancel") {
      const cancelButton = el.querySelector<HTMLElement>('[data-testid="vs-cancel"]');
      if (cancelButton !== null) {
        cancelButton.focus();
        focusWanted.current = { what: "settle", variant: want.variant };
        return;
      }
    }
    if (!settled) {
      // Attente en cours sans « Annuler » (retour à la variante d'avant) : focus gardé dans la synthèse.
      if (!el.contains(document.activeElement)) el.focus();
      return;
    }
    // La ligne de la variante attendue (gardée d'une lecture à l'autre), sinon l'analysée.
    const target =
      el.querySelector<HTMLElement>(`[data-testid="vs-variant"][data-variant="${want.variant}"]`) ??
      el.querySelector<HTMLElement>('[data-testid="vs-variant"][aria-current="true"]') ??
      el;
    target.focus();
    focusWanted.current = null;
  });

  if (summary === null) {
    return (
      <div className="vs" ref={root} tabIndex={-1} data-testid="variants-summary">
        {q.status === "error" ? <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} /> : <LoadingState />}
      </div>
    );
  }

  const previous = analyzedTarget(summary.variants, summary.renditions);
  const coverage = align === null ? null : stripCoverage(align);
  const partial =
    coverage === null
      ? null
      : t("vs-align-window", { first: formatInt(coverage.first, l), last: formatInt(coverage.last, l), total: formatInt(coverage.total, l) });
  const analyze = (variant: number): void => {
    setNotice(null);
    focusWanted.current = { what: "cancel", variant };
    onAnalyze?.();
    store
      .getState()
      .analyzeVariant(variant, previous)
      .catch((e: unknown) => {
        setNotice({ owner, text: t("vs-analyze-failed", { reason: hideUserinfo(failureText(asFailure(e)).message) }) });
        focusWanted.current = { what: "analyze", variant };
      });
  };
  const cancel = (): void => {
    setNotice(null);
    // Le bouton disparaît : le focus ira, l'attente finie, à la ligne de la variante d'avant.
    const back = store.getState().variantRequest?.previous;
    const variant = back?.kind === "variant" ? back.index : pending;
    if (variant !== null) focusWanted.current = { what: "settle", variant };
    store
      .getState()
      .cancelVariant()
      .catch((e: unknown) => setNotice({ owner, text: t("tree-cancel-failed", { reason: hideUserinfo(failureText(asFailure(e)).message) }) }));
  };

  const n = (v: number): string => formatInt(v, l);
  const counts = (errors: number, warnings: number): string =>
    [errors > 0 ? `${n(errors)}${NBSP}●` : "", warnings > 0 ? `${n(warnings)}${NBSP}▲` : ""].filter((x) => x !== "").join(" ");

  const variantRow = (v: VariantSummaryRow): JSX.Element => {
    const unreachable = v.error !== null;
    const isPending = pending === v.variant;
    const led: LedState = isPending ? "run" : unreachable ? "err" : LED_OF_STATE[v.led];
    const label = name(summary.variants, v.variant);
    const c = align === null ? null : columnOf(align, v.variant);
    const segs = t("vs-segments", { n: v.segments, count: n(v.segments), duration: durationLabel(v.listed_s).text.replace(/ /g, NBSP) });
    let action: JSX.Element;
    if (v.analyzed && !busy) {
      action = (
        <span className="vs-analyzed" data-testid="vs-analyzed">
          {t("vs-analyzed")}
        </span>
      );
    } else if (isPending) {
      action = (
        <span className="vs-pending">
          <span className="vs-pending-text">{t("tree-variant-pending")}</span>
          {canCancel && (
            <Tooltip content={t("tree-analyze-cancel-tip")}>
              <button type="button" className="vs-button" data-testid="vs-cancel" onClick={cancel}>
                {t("tree-analyze-cancel")}
              </button>
            </Tooltip>
          )}
        </span>
      );
    } else if (unreachable) {
      action = <span className="vs-none">—</span>;
    } else {
      action = (
        <Tooltip content={t("vs-analyze-tip")}>
          <button
            type="button"
            className="vs-button vs-analyze"
            data-testid="vs-analyze"
            data-variant={v.variant}
            aria-disabled={busy || undefined}
            onClick={() => {
              if (!busy) analyze(v.variant);
            }}
          >
            <svg width="11" height="11" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
              <path d="M7 5l12 7-12 7z" />
            </svg>
            {t("vs-analyze")}
          </button>
        </Tooltip>
      );
    }
    return (
      <tr
        key={`v${v.variant}`}
        className={unreachable ? "vs-row vs-unreachable" : "vs-row"}
        data-testid="vs-variant"
        data-variant={v.variant}
        data-led={led}
        aria-current={v.analyzed && !busy ? "true" : undefined}
        tabIndex={-1}
        aria-busy={isPending || undefined}
        onDoubleClick={() => {
          if (!busy && !v.analyzed && !unreachable) analyze(v.variant);
        }}
      >
        <td>
          <span className="vs-state">
            <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
            <span className="mono">{counts(v.errors, v.warnings)}</span>
          </span>
        </td>
        <th scope="row" translate="no">
          {label}
        </th>
        <td className="vs-num mono">{v.bandwidth === null ? "—" : rateLabel(v.bandwidth, l)}</td>
        <td className="vs-num mono">{v.resolution === null ? "—" : `${v.resolution[0]}${NBSP}×${NBSP}${v.resolution[1]}`}</td>
        <td className="mono" translate="no">
          {v.codecs ?? "—"}
        </td>
        <td className="vs-num">{unreachable ? "—" : segs}</td>
        <td>
          {unreachable ? (
            <span className="vs-error" data-testid="vs-error">
              {t("vs-unreachable", { reason: hideUserinfo(reason(v.error)) })}
            </span>
          ) : align === null || c === null ? (
            <span className="vs-none">{t("vs-align-none")}</span>
          ) : (
            <MiniStrip
              cells={stripOf(align, c)}
              base={align.variants[c] === align.base}
              label={label}
              misaligned={v.misaligned}
              partial={partial}
            />
          )}
        </td>
        <td>{v.encrypted ? t("vs-encrypted") : <span className="vs-none">{t("vs-clear")}</span>}</td>
        <td className="vs-action">{action}</td>
      </tr>
    );
  };

  const renditionRow = (r: RenditionSummaryRow): JSX.Element => {
    const led = LED_OF_STATE[r.led];
    const kind = t(`tree-rendition-${r.kind}`);
    const label = r.language === null ? `${kind} · ${r.name}` : t("tree-rendition-lang", { kind, language: r.language });
    return (
      <tr key={`r${r.rendition}`} className="vs-row" data-testid="vs-rendition" data-rendition={r.rendition} aria-current={r.analyzed ? "true" : undefined}>
        <td>
          <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
        </td>
        <th scope="row">{hideUserinfo(label)}</th>
        <td className="vs-num vs-none">—</td>
        <td className="vs-num vs-none">—</td>
        <td className="mono" translate="no">
          {hideUserinfo(r.group_id)}
        </td>
        <td className="vs-num vs-none">—</td>
        <td className="vs-none">—</td>
        <td className="vs-none">—</td>
        <td className="vs-action">
          {r.kind === "audio" ? (
            <Tooltip content={t("vs-m9-tip")}>
              <span className="vs-m9" tabIndex={0}>
                {t("vs-m9")}
              </span>
            </Tooltip>
          ) : r.analyzed ? (
            <span className="vs-analyzed">{t("vs-analyzed")}</span>
          ) : null}
        </td>
      </tr>
    );
  };

  const unreachable = summary.variants.filter((v) => v.error !== null).length;
  const shownNotice = notice !== null && notice.owner === owner ? notice.text : null;
  return (
    <div className={compact ? "vs compact" : "vs"} ref={root} tabIndex={-1} data-testid="variants-summary">
      <div className="vs-head">
        <span className="vs-title">{t("vs-title")}</span>
        {file !== null && (
          <Tooltip content={stripUserinfo(file.path)}>
            <span className="vs-file mono" tabIndex={0}>
              {hideUserinfo(file.name)}
            </span>
          </Tooltip>
        )}
        <span className="vs-fact">
          {t("vs-tolerance")} <strong>{tolText(summary.tolerance_ms)}</strong>
        </span>
        <span className="vs-spacer" />
        <span className="vs-fact" data-testid="vs-counts">
          {t("vs-counts", { variants: summary.variants.length, renditions: summary.renditions.length, unreachable })}
        </span>
      </div>
      {shownNotice !== null && (
        <div className="vs-notice" role="alert" data-testid="vs-notice">
          {shownNotice}
        </div>
      )}
      <div className="vs-body">
        <table className="vs-table" aria-label={t("vs-title")} data-testid="vs-table">
          <thead>
            <tr>
              <th scope="col">{t("vs-col-state")}</th>
              <th scope="col">{t("vs-col-name")}</th>
              <th scope="col" className="vs-num">
                {t("vs-col-rate")}
              </th>
              <th scope="col" className="vs-num">
                {t("vs-col-resolution")}
              </th>
              <th scope="col">{t("vs-col-codecs")}</th>
              <th scope="col" className="vs-num">
                {t("vs-col-segments")}
              </th>
              <th scope="col">
                <Tooltip content={t("vs-col-align-tip")}>
                  <span tabIndex={0}>{t("vs-col-align")}</span>
                </Tooltip>
                {partial !== null && (
                  <span className="vs-col-sub" data-testid="vs-align-window">
                    {partial}
                  </span>
                )}
              </th>
              <th scope="col">{t("vs-col-encryption")}</th>
              <th scope="col">
                <span className="vs-sr">{t("vs-col-action")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {summary.variants.map(variantRow)}
            {summary.renditions.map(renditionRow)}
          </tbody>
        </table>
        <p className="vs-foot">{t("vs-foot")}</p>
      </div>
    </div>
  );
}
