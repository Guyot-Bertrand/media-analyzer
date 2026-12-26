// Bandeau segment de la vue Transport (TransportView.dc.html, UI.SEG.TRANSPORT.01) : pour une
// variante, segment de l'image courante (index sur le total, 1re image, début, durée, origine
// listé ou reconstitué, URI copiable entière), segment précédent et suivant (boutons et
// Page préc. / Page suiv.), qui mènent à la 1re image indexée du segment voisin. Absent hors OTT
// (`FrameData.segment` absent). Les vues TR 101 290 et débits restent celles du TS.
import type { SegmentBrief, SegmentOriginName, SegmentView, SessionId } from "@contract";
import { useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useFrameItem } from "../../hooks/useFrameItem";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { copyText } from "../DataPanel/KeyValue";
import { useFailureText } from "../EmptyState/EmptyState";
import { NBSP, ORIGIN_LETTER, goToDecode, hasPeriod, originOf, seconds, timecode, uriParts } from "../SegmentsView/format";
import { useOttVersion } from "../SegmentsView/paged";
import { Tooltip } from "../Tooltip/Tooltip";

/** Segments lus d'un coup pour trouver le voisin qui a une image (segments absents sautés). */
const SCAN = 50;

/** Infobulle de chaque origine. */
const ORIGIN_TIP: Record<SegmentOriginName, string> = {
  listed: "tr-seg-origin-listed-tip",
  reconstructed: "tr-seg-origin-reconstructed-tip",
  computed: "tr-seg-origin-computed-tip",
};

/** Raccourcis du segment précédent et suivant. */
export const SEGMENT_SHORTCUTS = { prev: "PageUp", next: "PageDown" } as const;

/**
 * Segment de l'image courante (`frame_data`, lecture partagée avec les vues Vidéo et Données) et sa
 * ligne de la table (`segments`) ; `null` hors OTT ou tant que l'image n'est pas lue.
 */
export function useCurrentSegment(session: SessionId | null): { index: number; row: SegmentView | null; total: number | null } | null {
  const current = useApp((s) => s.current);
  const base = session !== null && current !== null ? { session, video: current.video } : null;
  const { item } = useFrameItem(base, current?.presIdx ?? null);
  const frameQ = useEngineQuery("frame_data", base !== null && item !== null ? { ...base, decode_idx: item.decode_idx } : null, {
    shared: true,
  });
  const frame = valueOf(frameQ);
  // Segment de la dernière image lue de la piste, gardé pendant la lecture de la suivante (le
  // bandeau et le focus de ses boutons ne disparaissent pas à chaque pas).
  const read = frame !== null && frame.video === current?.video ? { session, brief: frame.segment ?? null } : null;
  const [kept, setKept] = useState<{ session: SessionId | null; brief: SegmentBrief | null } | null>(null);
  if (read !== null && (kept?.session !== read.session || kept.brief?.index !== read.brief?.index || kept.brief?.uri !== read.brief?.uri)) {
    setKept(read);
  }
  const brief = read !== null ? read.brief : kept?.session === session ? kept.brief : null;
  const version = useOttVersion();
  const segQ = useEngineQuery("segments", session !== null && brief !== null ? { session, from: brief.index, count: 1 } : null, {
    version,
  });
  const page = valueOf(segQ);
  if (brief === null) return null;
  const row = page?.rows[0]?.index === brief.index ? page.rows[0] : null;
  return { index: brief.index, row, total: page?.total ?? null };
}

export function SegmentBanner({ session }: { session: SessionId }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const seg = useCurrentSegment(session);
  const [notice, setNotice] = useState<string | null>(null);
  const [copied, setCopied] = useState<{ uri: string; ok: boolean } | null>(null);

  const index = seg?.index ?? null;
  const total = seg?.total ?? null;
  const atFirst = index === null || index <= 0;
  const atLast = index === null || (total !== null && index >= total - 1);

  /** 1re image du segment voisin (sens `dir`) qui en a une ; les segments sans image sont sautés. */
  const step = (dir: 1 | -1): void => {
    if (index === null || (dir < 0 ? atFirst : atLast)) return;
    setNotice(null);
    const from = dir > 0 ? index + 1 : Math.max(0, index - SCAN);
    const count = dir > 0 ? SCAN : index - from;
    client
      .query("segments", { session, from, count })
      .then((page) => {
        const rows = dir > 0 ? page.rows : [...page.rows].reverse();
        const target = rows.find((r) => r.first_frame !== null && (dir > 0 ? r.index > index : r.index < index));
        if (target?.first_frame == null) {
          setNotice(t("tr-seg-none", { dir }));
          return undefined;
        }
        return goToDecode(client, store, session, target.first_frame);
      })
      .catch((e: unknown) => setNotice(t("seg-go-failed", { reason: failureText(asFailure(e)).message })));
  };
  useShortcuts([
    { keys: SEGMENT_SHORTCUTS.prev, run: () => step(-1), enabled: () => index !== null },
    { keys: SEGMENT_SHORTCUTS.next, run: () => step(1), enabled: () => index !== null },
  ]);

  if (seg === null) return null;
  const r = seg.row;
  const uri = r === null ? null : uriParts(r.uri);
  const copy = (): void => {
    if (uri === null) return;
    const full = uri.full;
    void copyText(full).then((o) => setCopied({ uri: full, ok: o.ok }));
  };
  const copiedHere = copied !== null && uri !== null && copied.uri === uri.full ? copied : null;
  const field = (key: string, label: string, tip: string, value: string): JSX.Element => (
    <Tooltip key={key} content={tip}>
      <span className="tr-seg-field" tabIndex={0} data-testid={`tr-seg-${key}`}>
        <span className="tr-seg-key">{label}</span>
        <span className="tr-seg-value mono">{value}</span>
      </span>
    </Tooltip>
  );
  const duration =
    r?.duration_s == null ? "—" : r.measured ? `≈${NBSP}${seconds(r.duration_s, l)}` : seconds(r.duration_s, l);
  const nav = (dir: 1 | -1): JSX.Element => {
    const off = dir < 0 ? atFirst : atLast;
    const id = dir < 0 ? "prev" : "next";
    return (
      <Tooltip content={t(dir < 0 ? "tr-seg-prev-tip" : "tr-seg-next-tip")}>
        <button
          type="button"
          className="tr-seg-nav"
          data-testid={`tr-seg-${id}`}
          aria-label={t(dir < 0 ? "tr-seg-prev" : "tr-seg-next")}
          aria-disabled={off || undefined}
          onClick={() => step(dir)}
        >
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d={dir < 0 ? "M15 6l-6 6 6 6" : "M9 6l6 6-6 6"} />
          </svg>
        </button>
      </Tooltip>
    );
  };
  return (
    <div role="group" aria-label={t("tr-seg-label")} className="tr-seg" data-testid="tr-seg" data-index={seg.index}>
      <div className="tr-seg-navs">
        {nav(-1)}
        {nav(1)}
      </div>
      <span className="tr-seg-title">{t("tr-seg-label")}</span>
      {field("index", t("tr-seg-index"), t("tr-seg-index-tip"), total === null ? n(seg.index) : t("tr-seg-of", { index: n(seg.index), total: n(total) }))}
      {field("first", t("tr-seg-first"), t("tr-seg-first-tip"), r?.first_frame == null ? "—" : n(r.first_frame))}
      {field("start", t("tr-seg-start"), t("tr-seg-start-tip"), r?.start_s == null ? "—" : timecode(r.start_s))}
      {field("duration", t("tr-seg-duration"), t(r?.measured === true ? "tr-seg-duration-measured-tip" : r != null && hasPeriod(r) ? "seg-dash-col-duration-tip" : "tr-seg-duration-tip"), duration)}
      {r !== null && (
        <Tooltip content={t(ORIGIN_TIP[originOf(r)])}>
          <span
            className={originOf(r) === "listed" ? "tr-seg-origin" : `tr-seg-origin tr-seg-origin-${originOf(r) === "computed" ? "c" : "r"}`}
            tabIndex={0}
            data-testid="tr-seg-origin"
            data-origin={originOf(r)}
          >
            <span className="tr-seg-chip mono" aria-hidden="true">
              {ORIGIN_LETTER[originOf(r)]}
            </span>
            {t(`seg-origin-${originOf(r)}`)}
          </span>
        </Tooltip>
      )}
      <span className="tr-seg-spacer" />
      {notice !== null && (
        <span className="tr-seg-notice" role="alert" data-testid="tr-seg-notice">
          {notice}
        </span>
      )}
      {uri !== null && (
        <Tooltip content={`${uri.full}\n${t("tr-seg-copy-tip")}`}>
          <button type="button" className="tr-seg-uri mono" data-testid="tr-seg-uri" aria-label={t("tr-seg-copy", { uri: uri.short })} onClick={copy}>
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M9 9h11v11H9zM5 15H4V4h11v1" />
            </svg>
            <span translate="no">{uri.short}</span>
          </button>
        </Tooltip>
      )}
      <span className="tr-seg-status" role="status" data-testid="tr-seg-copied">
        {copiedHere === null ? "" : t(copiedHere.ok ? "seg-detail-copied" : "seg-detail-copy-failed")}
      </span>
    </div>
  );
}
