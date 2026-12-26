// Détail du segment choisi, sous la table (SegmentsView.dc.html, HANDOFF Q2) : en-tête (séquence,
// URI entière (identifiants compris), origine, taille et durée, « Aller à la 1re image », copie de
// l'URL), paquets marquants d'un segment TS (PAT et PMT en tête, puis les paquets d'événements) et
// événements du segment, ceux du manifeste marqués « manifeste » (`segment_detail`). Segment fMP4
// (M8b) : son arbre des boîtes à la place (BoxTree sans barre d'outils, premier niveau donné par
// `segment_detail`), qui sert aussi une boîte demandée par le rapport dans ce segment.
import type { EventView, SegmentView, SessionId } from "@contract";
import { useCallback, useMemo, useState, type JSX } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { BoxTree } from "../BoxTree/BoxTree";
import { formatHex, formatPid } from "../../format/pid";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { EVENT_KIND_NAME, NBSP, ORIGIN_LETTER, dashNumber, hasPeriod, originOf, seconds, timecode, uriParts } from "./format";

/**
 * Source d'un événement : « manifeste, ligne 16 » (marqué), « segment · PID 0x01F4 » (TS),
 * « segment · emsg » (boîte `emsg` d'un MP4) ou « segment · piste 2 » (`emib` d'une piste MP4) ;
 * « fragment · … » pour un MP4 hors variante (aucun segment : dans une variante, chaque octet
 * appartient à un segment).
 */
export function EventSource({ e, upper }: { e: EventView; upper: boolean }): JSX.Element {
  const t = useT();
  if (e.source.type !== "bytes") {
    return (
      <span className="sg-src" data-source="manifest">
        <span className="sg-manifest-mark" data-testid="seg-event-manifest">
          {t("seg-event-source-manifest")}
        </span>
        <span className="mono">{t("seg-event-line", { line: e.source.line })}</span>
      </span>
    );
  }
  const fragment = e.segment === null;
  const text =
    e.kind === "emsg"
      ? t(fragment ? "seg-event-source-fragment-emsg" : "seg-event-source-emsg")
      : e.kind === "emib"
        ? t(fragment ? "seg-event-source-fragment-track" : "seg-event-source-track", { track: e.source.track })
        : t("seg-event-source-segment", { pid: formatPid(e.source.track, upper) });
  return (
    <span className="sg-src" data-source="bytes">
      {text}
    </span>
  );
}

/** Ce que dit un événement : schéma, valeur, identifiant (ce qui est connu). */
export function eventSummary(e: EventView): string {
  const parts = [e.scheme, e.value, e.id === null ? null : `ID="${e.id}"`].filter((x): x is string => x !== null && x !== "");
  return parts.join(" · ");
}

export function SegmentDetail({
  session,
  segment,
  chosen = false,
  local = false,
  onGo,
}: {
  session: SessionId;
  /** Un segment est choisi, même si sa ligne n'est pas encore lue (`segment` nul) : la place du détail est tenue. */
  chosen?: boolean;
  segment: SegmentView | null;
  /** fMP4 local : le détail d'un fragment est son arbre de boîtes (pas de paquets marquants). */
  local?: boolean;
  onGo: () => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const [attempt, setAttempt] = useState(0);
  const q = useEngineQuery("segment_detail", segment === null ? null : { session, segment: segment.index }, { attempt });
  const detail = valueOf(q);
  const [copied, setCopied] = useState<{ index: number; ok: boolean } | null>(null);
  const store = useAppStore();
  const boxTarget = useApp((s) => s.boxTarget);
  // Piste montrée (track_ID d'une piste MP4) : seuls ses `trun` mènent à leurs images.
  const pid = useApp((s) => s.selection.pid);
  const video = useApp((s) => s.selection.video);
  const trackVideo = useCallback((id: number) => (id === pid ? video : null), [pid, video]);
  const served = useCallback(() => store.setState({ boxTarget: null }), [store]);
  const segIndex = segment?.index ?? null;
  const scope = useMemo(() => (segIndex === null ? null : ({ type: "segment", index: segIndex } as const)), [segIndex]);

  if (segment === null) {
    return (
      <section className={chosen ? "sg-detail" : "sg-detail sg-detail--empty"} aria-label={t("seg-detail-label")} data-testid="seg-detail">
        {!chosen && <span className="sg-detail-none">{t(local ? "seg-detail-none-boxes" : "seg-detail-none")}</span>}
      </section>
    );
  }
  const uri = uriParts(segment.uri);
  const origin = originOf(segment);
  // MPD : `seq` n'est qu'une clé ; sans numéro ni instant, le rang de la colonne « N° ».
  const title = !hasPeriod(segment)
    ? t("seg-detail-title", { seq: formatInt(segment.seq, l) })
    : `${t("seg-detail-title", { seq: dashNumber(segment) ?? t("seg-dash-rank", { n: formatInt(segment.index, l) }) })} · Period[${segment.period}]`;
  const facts = [
    segment.size === null ? null : formatBytes(segment.size, l).replace(" ", NBSP),
    segment.duration_s === null ? null : segment.measured ? `≈${NBSP}${seconds(segment.duration_s, l)}` : seconds(segment.duration_s, l),
  ].filter((x): x is string => x !== null);
  const copy = (): void => {
    const index = segment.index;
    const done = (ok: boolean): void => setCopied({ index, ok });
    if (typeof navigator === "undefined" || navigator.clipboard === undefined) {
      done(false);
      return;
    }
    navigator.clipboard.writeText(uri.full).then(
      () => done(true),
      () => done(false),
    );
  };
  const copyState = copied !== null && copied.index === segment.index ? copied : null;
  const shown = detail !== null && detail.index === segment.index ? detail : null;

  let body: JSX.Element;
  if (shown === null) {
    body = q.status === "error" ? <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} /> : <LoadingState />;
  } else if (shown.boxes !== undefined && scope !== null) {
    const target = boxTarget !== null && boxTarget.scope.type === "segment" && boxTarget.scope.index === segment.index ? boxTarget : null;
    body = (
      <div className="sg-detail-boxes">
        <BoxTree
          key={segment.index}
          session={session}
          scope={scope}
          rootLabel={uri.short}
          initial={shown.boxes}
          toolbar={false}
          compact
          trackVideo={trackVideo}
          firstFrame={segment.first_frame}
          target={target}
          onTargetServed={served}
        />
      </div>
    );
  } else {
    body = (
      <div className="sg-detail-body">
        <div className="sg-packets">
          <div className="sg-detail-sub">{t("seg-detail-packets")}</div>
          {shown.psi.length === 0 ? (
            <span className="sg-detail-empty">{t("seg-detail-no-packets")}</span>
          ) : (
            <table className="sg-packet-table" aria-label={t("seg-detail-packets")} data-testid="seg-packets">
              <thead>
                <tr>
                  <th scope="col">{t("seg-detail-col-packet")}</th>
                  <th scope="col">{t("seg-detail-col-offset")}</th>
                  <th scope="col">{t("seg-detail-col-pid")}</th>
                  <th scope="col">{t("seg-detail-col-table")}</th>
                  <th scope="col">{t("seg-detail-col-version")}</th>
                </tr>
              </thead>
              <tbody>
                {shown.psi.map((p) => (
                  <tr key={p.packet} data-testid="seg-packet">
                    <td className="mono">{formatInt(p.packet, l)}</td>
                    <td className="mono">{formatHex(p.offset, 1, upper)}</td>
                    <td className="mono">{formatPid(p.pid, upper)}</td>
                    <td translate="no">{p.table}</td>
                    <td className="mono">{p.version === null ? "—" : p.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
        <div className="sg-seg-events">
          <div className="sg-detail-sub">{t("seg-detail-events")}</div>
          {shown.events.length === 0 ? (
            <span className="sg-detail-empty">{t("seg-detail-no-events")}</span>
          ) : (
            <ul className="sg-event-list" aria-label={t("seg-detail-events")}>
              {shown.events.map((e) => (
                <li key={e.seq} className="sg-event" data-testid="seg-detail-event" data-kind={e.kind}>
                  <svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true" className="sg-event-mark">
                    <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
                  </svg>
                  <span className="sg-event-text">
                    <span className="sg-event-head">
                      <span translate="no">{EVENT_KIND_NAME[e.kind]}</span> <span className="sg-event-id">{eventSummary(e)}</span>
                    </span>
                    <span className="sg-event-where">
                      <EventSource e={e} upper={upper} /> · {e.time_s === null ? t("seg-event-unplaced") : timecode(e.time_s)}
                    </span>
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    );
  }

  return (
    <section className={shown?.boxes !== undefined ? "sg-detail sg-detail--boxes" : "sg-detail"} aria-label={t("seg-detail-label")} data-testid="seg-detail">
      <div className="sg-detail-head">
        <span className="sg-detail-title">{title}</span>
        <span className="sg-detail-uri mono" data-testid="seg-detail-uri">
          {uri.full}
        </span>
        <span className="sg-origin">
          <span className="sg-origin-chip mono" aria-hidden="true">
            {ORIGIN_LETTER[origin]}
          </span>
          {t(`seg-origin-${origin}`)}
        </span>
        {facts.length > 0 && <span className="sg-detail-facts mono">{facts.join(" · ")}</span>}
        <span className="sg-spacer" />
        {copyState !== null && (
          <span className="sg-detail-copied" role="status">
            {t(copyState.ok ? "seg-detail-copied" : "seg-detail-copy-failed")}
          </span>
        )}
        <Tooltip content={t(segment.first_frame === null ? "seg-no-frame" : "seg-detail-go-tip")}>
          <button
            type="button"
            className="sg-button"
            data-testid="seg-detail-go"
            aria-disabled={segment.first_frame === null || undefined}
            onClick={() => {
              if (segment.first_frame !== null) onGo();
            }}
          >
            {t("seg-detail-go")}
          </button>
        </Tooltip>
        <Tooltip content={t("seg-detail-copy-tip")}>
          <button type="button" className="sg-button" onClick={copy}>
            {t("seg-detail-copy")}
          </button>
        </Tooltip>
      </div>
      {body}
    </section>
  );
}
