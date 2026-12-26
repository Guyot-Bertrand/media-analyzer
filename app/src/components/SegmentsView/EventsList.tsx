// Sous-onglet Événements de Segments (EventsList.dc.html, HANDOFF Q3) : liste complète des
// événements de la variante, virtualisée et lue par pages de 200 (type, origine manifeste ou
// segment, instant, segment, image, schéma, identifiant, durée, données hexadécimales). Les
// données entières de l'événement actif sont dessous. Double-clic ou Entrée : l'image de
// l'événement, ou la 1re image de son segment pour un événement de manifeste.
import type { EventView, SessionId } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { EventSource } from "./SegmentDetail";
import { EVENT_KIND_NAME, goToDecode, seconds, timecode } from "./format";
import { usePagedRows, useOttVersion } from "./paged";
import { VirtualGrid, useGridScroll, type GridColumn } from "./VirtualGrid";

export function EventsList({
  session,
  compact,
  dash = false,
  onTotal,
  reveal = null,
  onRevealed,
}: {
  session: SessionId;
  compact: boolean;
  /** Variante d'un MPD : infobulles et texte vide sans terme de HLS. */
  dash?: boolean;
  onTotal?: (n: number) => void;
  /** Événement demandé ailleurs (rang dans la liste, à partir de 0). */
  reveal?: { row: number; nonce: number } | null;
  onRevealed?: () => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const owner = `events:${session}`;
  const version = useOttVersion();
  const scroll = useGridScroll(owner);
  const rows = usePagedRows<EventView>(
    owner,
    version,
    // Liste par temps (instant affiché, puis `seq`) : `from` du moteur est le rang, à partir de 1 ;
    // la page de la ligne 0 lit donc à partir de 1.
    (from, count, signal) => client.query("events", { session, from: from + 1, count, order: "time" }, { signal }),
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

  const fail = (e: unknown): void => setNotice({ owner, text: t("seg-go-failed", { reason: failureText(asFailure(e)).message }) });
  /** Image de l'événement : la sienne, sinon la 1re de son segment (événement de manifeste). */
  const open = (i: number): void => {
    const e = rows.row(i);
    setNotice(null);
    if (e === undefined) return;
    if (e.frame !== null) {
      goToDecode(client, store, session, e.frame).catch(fail);
      return;
    }
    if (e.segment === null) {
      setNotice({ owner, text: t("seg-no-frame") });
      return;
    }
    client
      .query("segments", { session, from: e.segment, count: 1 })
      .then((page) => {
        const first = page.rows[0]?.first_frame ?? null;
        if (first === null) {
          setNotice({ owner, text: t("seg-no-frame") });
          return undefined;
        }
        return goToDecode(client, store, session, first);
      })
      .catch(fail);
  };

  const columns: GridColumn[] = [
    { key: "type", label: t("ev-col-type"), tip: t("ev-col-type-tip"), className: "sg-c-type" },
    { key: "origin", label: t("ev-col-origin"), tip: t(dash ? "ev-dash-col-origin-tip" : "ev-col-origin-tip"), className: "sg-c-src" },
    { key: "time", label: t("ev-col-time"), tip: t(dash ? "ev-dash-col-time-tip" : "ev-col-time-tip"), className: "sg-c-num" },
    { key: "segment", label: t("ev-col-segment"), tip: t("ev-col-segment-tip"), className: "sg-c-num" },
    { key: "frame", label: t("ev-col-frame"), tip: t(dash ? "ev-dash-col-frame-tip" : "ev-col-frame-tip"), className: "sg-c-num" },
    { key: "scheme", label: t("ev-col-scheme"), tip: t("ev-col-scheme-tip"), className: "sg-c-text" },
    { key: "id", label: t("ev-col-id"), tip: t("ev-col-id-tip"), className: "sg-c-text" },
    { key: "duration", label: t("ev-col-duration"), tip: t("ev-col-duration-tip"), className: "sg-c-num" },
    { key: "data", label: t("ev-col-data"), tip: t("ev-col-data-tip"), className: "sg-c-hex" },
  ];

  let body: JSX.Element;
  if (total === null) {
    body = rows.error !== null ? <ViewError error={rows.error} onRetry={rows.retry} /> : <LoadingState />;
  } else {
    body = (
      <VirtualGrid
        scroll={scroll}
        count={total}
        label={t(dash ? "ev-dash-table" : "ev-table")}
        tip={t("ev-table-tip")}
        columns={columns}
        template={
          compact
            ? "120px 150px 96px 64px 64px minmax(80px, 1fr) 80px 72px minmax(80px, 1fr)"
            : "150px 190px 112px 80px 80px minmax(120px, 1fr) 120px 84px minmax(160px, 1.4fr)"
        }
        testid="ev-table"
        active={active}
        onActive={(i) => setActiveState({ owner, index: i })}
        onOpen={open}
        empty={t(dash ? "ev-dash-none" : "ev-none")}
        reveal={reveal}
        {...(onRevealed === undefined ? {} : { onRevealed })}
        renderRow={(i) => {
          const e = rows.row(i);
          if (e === undefined) return null;
          const kind = EVENT_KIND_NAME[e.kind];
          const when = e.time_s === null ? t("seg-event-unplaced") : timecode(e.time_s);
          return {
            tip:
              e.source.type === "dash_event"
                ? `${t("ev-row-tip", { kind, time: when })}\nPeriod[${e.source.period}]/EventStream[${e.source.stream}]/Event[${e.source.event}]`
                : t("ev-row-tip", { kind, time: when }),
            className: e.kind === "id3" ? "sg-ev-regular" : undefined,
            data: { kind: e.kind, source: e.source.type },
            cells: [
              <span className="sg-evt-type" key="k" translate="no">
                <svg width="9" height="9" viewBox="0 0 12 12" aria-hidden="true">
                  <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
                </svg>
                {kind}
              </span>,
              <EventSource e={e} upper={upper} key="s" />,
              <span className={e.placed ? "mono" : "sg-unplaced"} key="w">
                {when}
              </span>,
              e.segment === null ? "—" : n(e.segment),
              e.frame === null ? "—" : n(e.frame),
              e.scheme ?? e.value ?? "—",
              e.id ?? "—",
              e.duration_s === null ? "—" : seconds(e.duration_s, l),
              <span className="mono sg-hex" key="h">
                {e.payload_hex}
              </span>,
            ],
          };
        }}
      />
    );
  }

  const shownNotice = notice !== null && notice.owner === owner ? notice.text : null;
  return (
    <div className="sg-events" data-testid="ev-list">
      <div className="sg-toolbar">
        <span className="sg-toolbar-title">{t("ev-title")}</span>
        <span className="sg-spacer" />
        {shownNotice !== null && (
          <span className="sg-notice" role="alert" data-testid="ev-notice">
            {shownNotice}
          </span>
        )}
        <span className="sg-hint">{t("ev-hint")}</span>
        {total !== null && <span className="mono">{t("ev-total", { n: total, count: n(total) })}</span>}
      </div>
      <div className="sg-table-area">{body}</div>
      <section className="sg-ev-detail" aria-label={t("ev-data-label")} data-testid="ev-data">
        {selected === undefined ? (
          <span className="sg-detail-none">{t("ev-data-none")}</span>
        ) : (
          <>
            <span className="sg-detail-sub">
              {t("ev-data-title", { kind: EVENT_KIND_NAME[selected.kind], seq: n(selected.seq) })}
            </span>
            <code className="sg-hex-full mono">{selected.payload_hex === "" ? "—" : selected.payload_hex}</code>
          </>
        )}
      </section>
    </div>
  );
}
