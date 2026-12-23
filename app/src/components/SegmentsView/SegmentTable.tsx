// Table des segments de la variante analysée (SegmentsView.dc.html, SEG.TABLE.01, UI.SEG.TAB.01) :
// grille virtualisée lue par pages de 200 lignes (n°, séquence, origine, URI raccourcie au dernier
// élément de chemin et entière en infobulle, début, durée, taille, état avec LED, événements). Un
// segment absent a sa LED rouge et la mention « absent (404) » d'après `SegmentView.error`. Clic :
// détail du segment dessous (paquets marquants et événements) ; double-clic ou Entrée : 1re image.
import type { SegmentView, SessionId } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useAppStore, useClient } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { LED_OF_STATE } from "../StructureTree/tree";
import { NBSP, goToDecode, seconds, timecode, uriParts } from "./format";
import { usePagedRows, useOttVersion } from "./paged";
import { SegmentDetail } from "./SegmentDetail";
import { VirtualGrid, useGridScroll, type GridColumn } from "./VirtualGrid";

/** LED d'un segment : rouge s'il est absent, sinon l'état agrégé de ses messages. */
export function segmentLed(r: SegmentView): LedState {
  return r.state === "missing" ? "err" : LED_OF_STATE[r.led];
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
  const rows = usePagedRows<SegmentView>(
    owner,
    version,
    (from, count, signal) => client.query("segments", { session, from, count }, { signal }),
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

  const columns: GridColumn[] = [
    { key: "n", label: t("seg-col-n"), tip: t("seg-col-n-tip"), className: "sg-c-num" },
    { key: "seq", label: t("seg-col-seq"), tip: t("seg-col-seq-tip"), className: "sg-c-num" },
    { key: "origin", label: t("seg-col-origin"), tip: t("seg-col-origin-tip"), className: "sg-c-origin" },
    { key: "uri", label: t("seg-col-uri"), tip: t("seg-col-uri-tip"), className: "sg-c-uri" },
    { key: "start", label: t("seg-col-start"), tip: t("seg-col-start-tip"), className: "sg-c-num" },
    { key: "duration", label: t("seg-col-duration"), tip: t("seg-col-duration-tip"), className: "sg-c-num" },
    { key: "size", label: t("seg-col-size"), tip: t("seg-col-size-tip"), className: "sg-c-num" },
    { key: "state", label: t("seg-col-state"), tip: t("seg-col-state-tip"), className: "sg-c-state" },
    { key: "events", label: t("seg-col-events"), tip: t("seg-col-events-tip"), className: "sg-c-events" },
  ];

  let body: JSX.Element;
  if (total === null) {
    body = rows.error !== null ? <ViewError error={rows.error} onRetry={rows.retry} /> : <LoadingState />;
  } else {
    body = (
      <VirtualGrid
        scroll={scroll}
        count={total}
        label={t("seg-table")}
        tip={t("seg-table-tip")}
        columns={columns}
        template={compact ? "48px 64px 96px minmax(120px, 1fr) 96px 84px 72px 72px 64px" : "56px 72px 112px minmax(160px, 1fr) 112px 96px 84px 84px 96px"}
        testid="seg-table"
        active={active}
        onActive={(i) => {
          setActiveState({ owner, index: i });
          onActiveRow?.(i);
        }}
        onOpen={open}
        empty={t("seg-none")}
        reveal={reveal}
        {...(onRevealed === undefined ? {} : { onRevealed })}
        renderRow={(i) => {
          const r = rows.row(i);
          if (r === undefined) return null;
          const uri = uriParts(r.uri);
          const missing = r.state === "missing";
          const led = segmentLed(r);
          const counts = [r.errors > 0 ? `${n(r.errors)}${NBSP}●` : "", r.warnings > 0 ? `${n(r.warnings)}${NBSP}▲` : ""]
            .filter((x) => x !== "")
            .join(" ");
          return {
            tip: t("seg-row-tip", { uri: uri.full, state: missing ? t("seg-state-missing", { reason: reason(r.error) }) : t(stateId(r)) }),
            className: r.reconstructed ? "sg-reconstructed" : undefined,
            data: { state: r.state, led, origin: r.reconstructed ? "reconstructed" : "listed" },
            cells: [
              n(r.index),
              n(r.seq),
              <span className="sg-origin" key="o">
                <span className="sg-origin-chip mono" aria-hidden="true">
                  {r.reconstructed ? "R" : "L"}
                </span>
                {t(r.reconstructed ? "seg-origin-reconstructed" : "seg-origin-listed")}
              </span>,
              <span className={missing ? "sg-uri sg-missing" : "sg-uri"} key="u" data-testid="seg-uri">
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
                </span>
              ),
            ],
          };
        }}
      />
    );
  }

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
              <span className="sg-origin">
                <Led state="err" size={11} label={t(LED_LABEL_IDS.err)} />
                {t("seg-legend-missing")}
              </span>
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
          {total !== null && <span className="mono">{t("seg-total", { n: total, count: n(total) })}</span>}
        </div>
      </div>
      <SegmentDetail session={session} segment={selected ?? null} local={local} onGo={() => active !== null && open(active)} />
    </div>
  );
}
