// Parties communes de la vue Manifeste d'une playlist HLS et d'un MPD : barre d'outils (lecture
// seule, nombre de lignes, copie), barre de l'URL et des compteurs, légende, compteur de la marge,
// navigation au clavier et ligne ramenée dans la vue.
import type { LineCounts, ManifestText } from "@contract";
import type { JSX, ReactNode } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { scrollTopFor } from "../ReportTable/pages";
import type { GridScroll } from "../SegmentsView/VirtualGrid";
import { Tooltip } from "../Tooltip/Tooltip";

/** Messages d'une ligne, ou de toutes. */
export type Counts = Pick<LineCounts, "errors" | "warnings" | "infos">;

/** Somme des messages de `all`. */
export function totalOf(all: Iterable<Counts>): Counts {
  const out = { errors: 0, warnings: 0, infos: 0 };
  for (const x of all) {
    out.errors += x.errors;
    out.warnings += x.warnings;
    out.infos += x.infos;
  }
  return out;
}

/** LED de la marge : la gravité la plus haute des messages de la ligne. */
function marginLed(e: number, w: number): "err" | "warn" | "info" {
  return e > 0 ? "err" : w > 0 ? "warn" : "info";
}

/** Compteur des messages de la ligne `no` (clic délégué à la grille par `data-reveal`). */
export function MarginCount({ counts: x, no }: { counts: Counts; no: number }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const led = marginLed(x.errors, x.warnings);
  return (
    <Tooltip content={t("manifest-margin-tip", { errors: x.errors, warnings: x.warnings, infos: x.infos, line: formatInt(no, l) })}>
      <span className={`mf-count mf-count-${led}`} data-testid="mf-count" data-reveal={no}>
        <Led state={led} size={10} label={t(LED_LABEL_IDS[led])} />
        <span className="mono">{formatInt(x.errors + x.warnings + x.infos, l)}</span>
      </span>
    </Tooltip>
  );
}

/** Ramène la ligne `i` sur `count` dans la vue (`center` : au milieu, pour un saut depuis le rapport). */
export function bringRow(el: HTMLElement | null, scroll: GridScroll, i: number, count: number, center: boolean): void {
  if (el === null) return;
  const { rowH, viewport } = scroll;
  // Au milieu de la vue : la ligne d'une demi-vue plus bas, mise en bas de la vue depuis le haut de
  // la liste.
  const half = Math.floor(viewport / rowH / 2);
  const raw = center
    ? scrollTopFor(Math.min(count - 1, i + half), count, rowH, 0, viewport)
    : scrollTopFor(i, count, rowH, el.scrollTop, viewport);
  const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
  if (el.scrollTop !== st) el.scrollTop = st;
  scroll.setTop(st);
}

/** Ligne visée par une touche de navigation depuis `active` ; `null` : autre touche. */
export function rowAfter(key: string, active: number | null, count: number, scroll: GridScroll): number | null {
  const page = Math.max(1, Math.floor(scroll.viewport / scroll.rowH));
  const at = active ?? -1;
  switch (key) {
    case "ArrowDown":
      return at + 1;
    case "ArrowUp":
      return at <= 0 ? 0 : at - 1;
    case "PageDown":
      return at + page;
    case "PageUp":
      return at - page;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

/** Copie `text` dans le presse-papiers ; `done` : fait, ou impossible. */
export function copyText(text: string, done: (ok: boolean) => void): void {
  if (typeof navigator === "undefined" || navigator.clipboard === undefined) {
    done(false);
    return;
  }
  navigator.clipboard.writeText(text).then(
    () => done(true),
    () => done(false),
  );
}

export function ManifestFrame({
  compact,
  playlist,
  text,
  totals,
  tools,
  originals,
  copyTip,
  copied,
  onCopy,
  totalIds,
  legend,
  children,
}: {
  compact: boolean;
  /** Clé de la playlist montrée. */
  playlist: string;
  /** Texte lu ; `null` tant qu'il ne l'est pas. */
  text: ManifestText | null;
  /** Messages de toutes ses lignes. */
  totals: Counts;
  /** Début de la barre d'outils. */
  tools: ReactNode;
  /** Lignes du texte d'origine. */
  originals: number;
  copyTip: string;
  /** Issue de la dernière copie. */
  copied: boolean | null;
  onCopy: () => void;
  /** Libellés des compteurs de messages. */
  totalIds: Record<"err" | "warn" | "info", string>;
  /** Entrée de la légende pour les lignes ajoutées par l'analyse. */
  legend: ReactNode;
  children: ReactNode;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const sums = { err: totals.errors, warn: totals.warnings, info: totals.infos };
  return (
    <div className={compact ? "mf compact" : "mf"} data-testid="manifest-view" data-playlist={playlist}>
      <div role="toolbar" aria-label={t("manifest-toolbar")} className="mf-toolbar">
        {tools}
        <div className="mf-spacer" />
        <Tooltip content={t("manifest-readonly-tip")}>
          <span className="mf-ro" role="note" tabIndex={0} data-testid="mf-readonly">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z" />
            </svg>
            {t("manifest-readonly")}
          </span>
        </Tooltip>
        {text !== null && (
          <span className="mf-meta mono" data-testid="mf-lines">
            {t("manifest-lines", { n: originals, count: n(originals) })}
          </span>
        )}
        <Tooltip content={copyTip}>
          <button
            type="button"
            className="mf-icon-button"
            aria-label={t("manifest-copy")}
            aria-disabled={text === null ? true : undefined}
            data-testid="mf-copy"
            onClick={() => {
              if (text !== null) onCopy();
            }}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M9 9h11v11H9zM5 15H4V4h11v1" />
            </svg>
          </button>
        </Tooltip>
      </div>
      <div className="mf-urlbar">
        <span className="mf-url mono" translate="no" data-testid="mf-url">
          {text === null ? "" : text.uri}
        </span>
        <span className="mf-status" role="status">
          {copied === null ? "" : t(copied ? "manifest-copied" : "manifest-copy-failed")}
        </span>
        <div className="mf-spacer" />
        {text !== null &&
          (["err", "warn", "info"] as const satisfies LedState[]).map((led) => (
            <Tooltip key={led} content={t(totalIds[led], { n: sums[led], count: n(sums[led]) })}>
              <span className="mf-total" data-testid={`mf-total-${led}`} tabIndex={0}>
                <Led state={led} size={10} label={t(totalIds[led], { n: sums[led], count: n(sums[led]) })} />
                <span className="mono">{n(sums[led])}</span>
              </span>
            </Tooltip>
          ))}
      </div>
      <div className="mf-body">{children}</div>
      <div className="mf-legend" data-testid="mf-legend">
        <span className="mf-legend-item">
          <span className="mf-legend-no mono" aria-hidden="true">
            37
          </span>
          {t("manifest-legend-line")}
        </span>
        {legend}
        <span className="mf-legend-item">
          <Led state="err" size={10} label={t(LED_LABEL_IDS.err)} />
          {t("manifest-legend-margin")}
        </span>
      </div>
    </div>
  );
}
