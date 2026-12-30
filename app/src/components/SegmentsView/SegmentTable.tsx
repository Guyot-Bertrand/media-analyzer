// Table des segments de la variante analysée (SegmentsView.dc.html, SEG.TABLE.01, UI.SEG.TAB.01) :
// grille virtualisée lue par pages de 200 lignes (n°, séquence, origine, URI raccourcie au dernier
// élément de chemin et entière en infobulle, début, durée, taille, état avec LED, événements). Un
// segment absent a sa LED rouge et la mention « absent (404) » d'après `SegmentView.error`. Clic :
// détail du segment dessous (paquets marquants et événements) ; double-clic ou Entrée : 1re image.
// MPD (UI.DASH.SEG.01) : la colonne « Séquence » dit la Period et le `$Number$` (ou le `$Time$`),
// jamais la clé `seq` ; origine « calculé » ; un trait sépare les Period ; le pied compte les
// segments par origine ; un segment absent a l'état que le moteur lui donne (au bord d'un direct,
// une information).
import type { SegmentTally, SegmentView, SessionId } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useAppStore, useClient } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { LED_OF_STATE } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { NBSP, ORIGIN_LETTER, dashPlace, goToDecode, hasPeriod, originOf, seconds, timecode, uriParts } from "./format";
import { usePagedRows, useOttVersion } from "./paged";
import { SegmentDetail } from "./SegmentDetail";
import { VirtualGrid, useGridScroll, type GridColumn } from "./VirtualGrid";

/**
 * LED d'un segment : rouge s'il est absent, sinon l'état agrégé de ses messages. MPD, ou segment qu'une
 * copie locale n'a pas : toujours l'état du moteur ; absent sans message grave, une information. Absence
 * déclarée par la playlist (`EXT-X-GAP`) : une information.
 */
export function segmentLed(r: SegmentView): LedState {
  if (r.state !== "missing") return LED_OF_STATE[r.led];
  if (r.error === "gap") return "info";
  if (!hasPeriod(r) && r.error?.startsWith("not_copied") !== true) return "err";
  return r.led === "error" || r.led === "warning" ? LED_OF_STATE[r.led] : "info";
}

/**
 * Compte des segments d'un MPD par origine : « 6 segments calculés · $Number$ 1 à 6 » ; plusieurs
 * Period : leur total et leur nombre, chacune en infobulle.
 */
function useTallyText(): (tallies: readonly SegmentTally[]) => { text: string; tip: string } {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  return (tallies) => {
    const one = (origin: SegmentTally["origin"], n: number, own: SegmentTally | null): string => {
      const args = { n, count: formatInt(n, l) };
      if (origin === "reconstructed") return t("tree-segments-reconstructed", args);
      if (origin === "listed") return t("tree-dash-segments-listed", args);
      const span = own?.numbers ?? own?.times;
      if (span === undefined) return t("tree-dash-segments-computed", args);
      return t(own?.numbers === undefined ? "seg-computed-summary-time" : "seg-computed-summary", { ...args, first: String(span[0]), last: String(span[1]) });
    };
    const periods = [...new Set(tallies.map((x) => x.period))];
    const origins = (["computed", "listed", "reconstructed"] as const).filter((o) => tallies.some((x) => x.origin === o));
    const parts = (own: readonly SegmentTally[], single: boolean): string[] =>
      origins.flatMap((o) => {
        const same = own.filter((x) => x.origin === o);
        return same.length === 0 ? [] : [one(o, same.reduce((sum, x) => sum + x.count, 0), single ? (same[0] ?? null) : null)];
      });
    const many = periods.length > 1;
    const text = [...parts(tallies, !many), ...(many ? [t("tree-dash-periods", { n: periods.length, count: formatInt(periods.length, l) })] : [])].join(" · ");
    const tip = periods.map((p) => t("seg-dash-period-segments", { period: `Period[${p}]`, segments: parts(tallies.filter((x) => x.period === p), true).join(" · ") })).join("\n");
    return { text, tip };
  };
}

/** Raison d'un segment absent : statut HTTP tel quel, genre d'échec traduit. */
export function useMissingReason(): (error: string | null) => string {
  const t = useT();
  return (error) => {
    switch (error) {
      case null:
        return "—";
      case "timeout":
        return t("seg-error-timeout");
      case "unreachable":
        return t("seg-error-unreachable");
      case "certificate":
        return t("seg-error-certificate");
      case "protocol":
        return t("seg-error-protocol");
      case "too_large":
        return t("seg-error-too-large");
      case "cancelled":
        return t("seg-error-cancelled");
      case "refused":
        return t("seg-error-refused");
      case "not_copied":
        return t("seg-error-not-copied");
      case "not_copied_pending":
        return t("seg-error-not-copied-pending");
      case "not_copied_not_media":
        return t("seg-error-not-copied-not-media");
      case "not_copied_unreadable":
        return t("seg-error-not-copied-unreadable");
      case "not_copied_place":
        return t("seg-error-not-copied-place");
      case "not_copied_uncopiable":
        return t("seg-error-not-copied-uncopiable");
      case "copy_altered":
        return t("seg-error-copy-altered");
      case "gap":
        return t("seg-error-gap");
      default:
        return error;
    }
  };
}

/** Libellé de l'état de lecture d'un segment (infobulle de la ligne). */
function stateId(r: SegmentView): string {
  switch (r.state) {
    case "unread":
      return "seg-state-unread";
    case "cached":
      return "seg-state-cached";
    case "read":
      return "seg-state-read";
    case "missing":
      return "seg-state-missing";
  }
}

export function SegmentTable({
  session,
  compact,
  onTotal,
  reveal = null,
  onRevealed,
  onActiveRow,
  local = false,
  dash = null,
}: {
  session: SessionId;
  compact: boolean;
  onTotal?: (n: number) => void;
  /** Segment demandé ailleurs (rang dans la table, à partir de 0). */
  reveal?: { row: number; nonce: number } | null;
  onRevealed?: () => void;
  /** Ligne rendue active (clic, clavier, ligne demandée ailleurs) : frise des fragments. */
  onActiveRow?: (row: number) => void;
  /** fMP4 local (fragments d'un fichier seul) : ni légende d'origine, détail vide propre. */
  local?: boolean;
  /** Variante d'un MPD ; `pending` : son index (`sidx`) n'est pas encore lu ; `failed` : il est illisible. */
  dash?: { pending: boolean; failed: boolean } | null;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const store = useAppStore();
  const reason = useMissingReason();
  const failureText = useFailureText();
  const owner = `segments:${session}`;
  const version = useOttVersion();
  const scroll = useGridScroll(owner);
  // Compte de toute la table, rendu avec chaque page.
  const [tallies, setTallies] = useState<{ owner: string; value: SegmentTally[] | null } | null>(null);
  const tallyText = useTallyText();
  const rows = usePagedRows<SegmentView>(
    owner,
    version,
    async (from, count, signal) => {
      const page = await client.query("segments", { session, from, count }, { signal });
      setTallies({ owner, value: page.tallies ?? null });
      return page;
    },
    scroll.first,
    scroll.last,
  );
  const [activeState, setActiveState] = useState<{ owner: string; index: number } | null>(null);
  const [notice, setNotice] = useState<{ owner: string; text: string } | null>(null);
  const total = rows.total;
  useEffect(() => {
    if (total !== null) onTotal?.(total);
  }, [total, onTotal]);
  const active = activeState !== null && activeState.owner === owner && total !== null && activeState.index < total ? activeState.index : null;
  const selected = active === null ? undefined : rows.row(active);
  const n = (v: number): string => formatInt(v, l);

  const open = (i: number): void => {
    const r = rows.row(i);
    setNotice(null);
    if (r === undefined) return;
    if (r.first_frame === null) {
      setNotice({ owner, text: t("seg-no-frame") });
      return;
    }
    goToDecode(client, store, session, r.first_frame).catch((e: unknown) =>
      setNotice({ owner, text: t("seg-go-failed", { reason: failureText(asFailure(e)).message }) }),
    );
  };

  const mpd = dash !== null;
  const columns: GridColumn[] = [
    { key: "n", label: t("seg-col-n"), tip: t(mpd ? "seg-dash-col-n-tip" : "seg-col-n-tip"), className: "sg-c-num" },
    { key: "seq", label: t("seg-col-seq"), tip: t(mpd ? "seg-dash-col-seq-tip" : "seg-col-seq-tip"), className: "sg-c-num" },
    { key: "origin", label: t("seg-col-origin"), tip: t(mpd ? "seg-dash-col-origin-tip" : "seg-col-origin-tip"), className: "sg-c-origin" },
    { key: "uri", label: t("seg-col-uri"), tip: t("seg-col-uri-tip"), className: "sg-c-uri" },
    { key: "start", label: t("seg-col-start"), tip: t(mpd ? "seg-dash-col-start-tip" : "seg-col-start-tip"), className: "sg-c-num" },
    { key: "duration", label: t("seg-col-duration"), tip: t(mpd ? "seg-dash-col-duration-tip" : "seg-col-duration-tip"), className: "sg-c-num" },
    { key: "size", label: t("seg-col-size"), tip: t("seg-col-size-tip"), className: "sg-c-num" },
    { key: "state", label: t("seg-col-state"), tip: t("seg-col-state-tip"), className: "sg-c-state" },
    { key: "events", label: t("seg-col-events"), tip: t(mpd ? "seg-dash-col-events-tip" : "seg-col-events-tip"), className: "sg-c-events" },
  ];

  // Index à lire ou illisible : aucune table à montrer, la requête n'en dit pas la cause.
  const unknown = dash?.failed === true ? "seg-dash-index-failed" : dash?.pending === true ? "tree-dash-segments-pending" : null;
  const count = total ?? (unknown !== null && rows.error !== null ? 0 : null);
  let body: JSX.Element;
  if (count === null) {
    body = rows.error !== null ? <ViewError error={rows.error} onRetry={rows.retry} /> : <LoadingState />;
  } else {
    body = (
      <VirtualGrid
        scroll={scroll}
        count={count}
        label={t(mpd ? "seg-dash-table" : "seg-table")}
        tip={t("seg-table-tip")}
        columns={columns}
        template={
          mpd
            ? compact
              ? "40px 132px 88px minmax(110px, 1fr) 92px 72px 68px 64px 104px"
              : "56px 156px 104px minmax(160px, 1fr) 112px 96px 84px 84px 120px"
            : compact ? "48px 64px 96px minmax(120px, 1fr) 96px 84px 72px 72px 64px" : "56px 72px 112px minmax(160px, 1fr) 112px 96px 84px 84px 96px"
        }
        testid="seg-table"
        active={active}
        onActive={(i) => {
          setActiveState({ owner, index: i });
          onActiveRow?.(i);
        }}
        onOpen={open}
        empty={t(unknown ?? "seg-none")}
        reveal={reveal}
        {...(onRevealed === undefined ? {} : { onRevealed })}
        renderRow={(i) => {
          const r = rows.row(i);
          if (r === undefined) return null;
          const uri = uriParts(r.uri);
          const missing = r.state === "missing";
          const led = segmentLed(r);
          const origin = originOf(r);
          const fromMpd = r.manifest_events ?? 0;
          const classes = [
            origin === "listed" ? "" : `sg-${origin}`,
            hasPeriod(r) && r.marks.includes("period_change") ? "sg-period-start" : "",
          ].filter((c) => c !== "");
          const counts = [r.errors > 0 ? `${n(r.errors)}${NBSP}●` : "", r.warnings > 0 ? `${n(r.warnings)}${NBSP}▲` : ""]
            .filter((x) => x !== "")
            .join(" ");
          return {
            tip: t("seg-row-tip", { uri: uri.full, state: missing ? t("seg-state-missing", { reason: reason(r.error) }) : t(stateId(r)) }),
            className: classes.length === 0 ? undefined : classes.join(" "),
            data: { state: r.state, led, origin },
            cells: [
              n(r.index),
              hasPeriod(r) ? dashPlace(r) : n(r.seq),
              <span className="sg-origin" key="o">
                <span className="sg-origin-chip mono" aria-hidden="true">
                  {ORIGIN_LETTER[origin]}
                </span>
                {t(`seg-origin-${origin}`)}
              </span>,
              <span className={missing && led === "err" ? "sg-uri sg-missing" : "sg-uri"} key="u" data-testid="seg-uri">
                {missing ? `${uri.short} · ${t("seg-state-missing", { reason: reason(r.error) })}` : uri.short}
              </span>,
              r.start_s === null ? "—" : timecode(r.start_s),
              r.duration_s === null ? "—" : r.measured ? `≈${NBSP}${seconds(r.duration_s, l)}` : seconds(r.duration_s, l),
              r.size === null ? "—" : formatBytes(r.size, l).replace(" ", NBSP),
              <span className="sg-state" key="s">
                <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
                <span className="mono">{counts}</span>
              </span>,
              r.events === 0 ? (
                ""
              ) : (
                <span className="sg-evt" key="e">
                  <svg width="8" height="8" viewBox="0 0 12 12" aria-hidden="true">
                    <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
                  </svg>
                  {n(r.events)}
                  {fromMpd > 0 && (
                    <span className="sg-manifest-mark" data-testid="seg-row-manifest">
                      {fromMpd === r.events ? t("seg-event-source-manifest") : t("seg-events-manifest", { count: n(fromMpd) })}
                    </span>
                  )}
                </span>
              ),
            ],
          };
        }}
      />
    );
  }

  const counted = mpd && tallies !== null && tallies.owner === owner ? tallies.value : null;
  const summary = counted === null || counted.length === 0 ? null : tallyText(counted);
  const shownNotice = notice !== null && notice.owner === owner ? notice.text : null;
  return (
    <div className="sg-segments" data-testid="seg-segments">
      <div className="sg-table-area">
        {body}
        <div className="sg-foot">
          {!local && (
            <>
              <span className="sg-legend" data-testid="seg-legend">
                {t("seg-legend")}
              </span>
              <span className="sg-origin">
                <span className="sg-origin-chip mono" aria-hidden="true">
                  L
                </span>
                {t("seg-origin-listed")}
              </span>
              <span className="sg-origin sg-reconstructed-sample">
                <span className="sg-origin-chip mono" aria-hidden="true">
                  R
                </span>
                {t("seg-origin-reconstructed")}
              </span>
              {mpd ? (
                <span className="sg-origin sg-computed-sample">
                  <span className="sg-origin-chip mono" aria-hidden="true">
                    C
                  </span>
                  {t("seg-origin-computed")}
                </span>
              ) : (
                <span className="sg-origin">
                  <Led state="err" size={11} label={t(LED_LABEL_IDS.err)} />
                  {t("seg-legend-missing")}
                </span>
              )}
            </>
          )}
          <span className="sg-spacer" />
          {shownNotice !== null && (
            <span className="sg-notice" role="alert" data-testid="seg-notice">
              {shownNotice}
            </span>
          )}
          {rows.error !== null && total !== null && (
            <button type="button" className="sg-link" onClick={rows.retry}>
              {t("action-retry")}
            </button>
          )}
          {summary !== null ? (
            <Tooltip content={summary.tip}>
              <span tabIndex={0} data-testid="seg-summary">
                {summary.text}
              </span>
            </Tooltip>
          ) : (
            total !== null && !(total === 0 && unknown !== null) && <span className="mono">{t("seg-total", { n: total, count: n(total) })}</span>
          )}
        </div>
      </div>
      {/* Table vide ou illisible : aucun segment à choisir, donc pas d'invite. */}
      {count !== 0 && !(count === null && rows.error !== null) && (
        <SegmentDetail session={session} segment={selected ?? null} chosen={active !== null} local={local} onGo={() => active !== null && open(active)} />
      )}
    </div>
  );
}
