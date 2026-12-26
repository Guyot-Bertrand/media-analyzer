// Rubriques OTT du panneau Données (DataPanel.dc.html, DATA.SEG.01) : groupe « Segment » de l'image
// courante (n° sur le total, séquence, URI copiable entière, origine listé / reconstitué,
// début, durée déclarée ou « ≈ » mesurée) et « Événements actifs à cette image » (cartes repliables :
// genre, identifiant, source ; schéma, durée ; données en hexadécimal une fois dépliées), avec leurs
// liens vers les vues existantes (Segments, Segments › Événements, Manifeste à la ligne). Onglet
// « Manifeste » quand aucune variante n'est analysée : manifeste maître et playlist choisie.
import type { EventView, FrameData, ManifestRef, SessionId, StructureNode } from "@contract";
import { useState, type JSX } from "react";
import { useEngineQuery, errorOf, valueOf } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { EventSource, eventSummary } from "../SegmentsView/SegmentDetail";
import { EVENT_KIND_NAME, NBSP, ORIGIN_LETTER, dashPlace, hasPeriod, originOf, seconds, showEvent, timecode, uriParts } from "../SegmentsView/format";
import { useOttVersion } from "../SegmentsView/paged";
import { isDash } from "../StructureTree/dash";
import { bandwidthLabel, durationLabel, ottNodes, variantLabel } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { Group, Pending } from "./Group";
import { KeyValue } from "./KeyValue";

/** Playlist de la variante ou du rendu analysé (cible des liens vers le manifeste) ; DASH : le MPD. */
export function playlistOf(analyzed: StructureNode | null): ManifestRef | null {
  const k = analyzed?.kind;
  if ((k?.type === "variant" || k?.type === "rendition") && k.dash != null) return { type: "master" };
  if (k?.type === "variant") return { type: "variant", variant: k.variant };
  if (k?.type === "rendition") return { type: "rendition", rendition: k.rendition };
  return null;
}

/** Lien vers une autre vue (style de lien, focus de la règle globale). */
function ViewLink({ id, label, tip, onGo }: { id: string; label: string; tip: string; onGo: () => void }): JSX.Element {
  return (
    <Tooltip content={tip}>
      <button type="button" className="dp-link" data-testid={id} onClick={onGo}>
        {label}
      </button>
    </Tooltip>
  );
}

/** Groupe « Segment » de l'image courante (`FrameData.segment` et sa ligne de la table). */
export function SegmentGroup({ session, frame }: { session: SessionId; frame: FrameData }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const store = useAppStore();
  const brief = frame.segment ?? null;
  const version = useOttVersion();
  const q = useEngineQuery("segments", brief === null ? null : { session, from: brief.index, count: 1 }, { version });
  if (brief === null) return null;
  const page = valueOf(q);
  const row = page?.rows[0]?.index === brief.index ? page.rows[0] : null;
  const uri = uriParts(row?.uri ?? brief.uri);
  const dash = "—";
  // MPD : numéro et Period à la place de la clé `seq`, infobulles sans terme de HLS.
  const mpd = hasPeriod(brief);
  const origin = row === null ? "listed" : originOf(row);
  const duration =
    row?.duration_s == null
      ? dash
      : row.measured
        ? t("data-seg-duration-measured", { value: `≈${NBSP}${seconds(row.duration_s, l)}` })
        : t("data-seg-duration-declared", { value: seconds(row.duration_s, l) });
  return (
    <Group id="segment" titleId="data-group-segment" error={row === null ? errorOf(q) : null}>
      <KeyValue keyId="data-seg-n" tipId="data-seg-n-tip" value={page === null ? n(brief.index) : `${n(brief.index)} / ${n(page.total)}`} />
      <KeyValue keyId="data-seg-seq" tipId={mpd ? "data-seg-dash-seq-tip" : "data-seg-seq-tip"} value={mpd ? dashPlace(brief) : n(brief.seq)} />
      <KeyValue keyId="data-seg-uri" tipId="data-seg-uri-tip" value={uri.short} copyValue={uri.full} raw />
      {row === null ? (
        errorOf(q) === null && <Pending />
      ) : (
        <>
          <KeyValue
            keyId="data-seg-origin"
            tipId={mpd ? "data-seg-dash-origin-tip" : "data-seg-origin-tip"}
            value={t(`seg-origin-${origin}`)}
            mono={false}
            lead={
              <span className={origin === "listed" ? "dp-origin mono" : `dp-origin dp-origin-${origin === "computed" ? "c" : "r"} mono`} aria-hidden="true" data-testid="data-seg-chip">
                {ORIGIN_LETTER[origin]}
              </span>
            }
          />
          <KeyValue keyId="data-seg-start" tipId="data-seg-start-tip" value={row.start_s === null ? dash : timecode(row.start_s)} />
          <KeyValue keyId="data-seg-duration" tipId={mpd ? "data-seg-dash-duration-tip" : "data-seg-duration-tip"} value={duration} />
        </>
      )}
      <div className="dp-links">
        <ViewLink
          id="data-seg-show"
          label={t("data-seg-show")}
          tip={t("data-seg-show-tip")}
          onGo={() => store.getState().showSegments("segments", brief.index)}
        />
      </div>
    </Group>
  );
}

/** Une carte d'événement actif : repliable, données en hexadécimal une fois dépliée. */
function EventCard({ e, playlist }: { e: EventView; playlist: ManifestRef | null }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const client = useClient();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const [open, setOpen] = useState(false);
  const kind = EVENT_KIND_NAME[e.kind];
  const summary = eventSummary(e);
  const line = e.source.type === "bytes" ? null : e.source.line;
  return (
    <div className="dp-event" data-testid="data-event" data-seq={e.seq} data-kind={e.kind}>
      <Tooltip content={t(open ? "data-event-fold-tip" : "data-event-unfold-tip")}>
        <button type="button" className="dp-event-head" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          <svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true" className="dp-event-mark">
            <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" />
          </svg>
          <span className="dp-event-kind" translate="no">
            {kind}
          </span>
          <span className="dp-event-id mono" translate="no">
            {summary === "" ? dash() : summary}
          </span>
          <EventSource e={e} upper={upper} />
        </button>
      </Tooltip>
      <div className="dp-event-body">
        <span className="dp-event-row">
          <span className="dp-event-key">{t("data-event-time")}</span>
          <span className="mono">{e.time_s === null ? t("seg-event-unplaced") : timecode(e.time_s)}</span>
        </span>
        <span className="dp-event-row">
          <span className="dp-event-key">{t("data-event-duration")}</span>
          <span className="mono">{e.duration_s === null ? dash() : seconds(e.duration_s, l)}</span>
        </span>
        {open && (
          <code className="dp-event-hex mono" data-testid="data-event-hex">
            {e.payload_hex === "" ? dash() : e.payload_hex}
          </code>
        )}
        <span className="dp-links">
          <ViewLink
            id="data-event-show"
            label={t("data-event-show")}
            tip={t("data-event-show-tip")}
            onGo={() => {
              // Liste par temps : rang de l'événement demandé au moteur.
              const session = store.getState().sessionId;
              if (session !== null) showEvent(client, store, session, e.seq).catch(() => undefined);
            }}
          />
          {line !== null && playlist !== null && (
            <ViewLink
              id="data-event-line"
              label={t("data-event-line", { line })}
              tip={t("data-event-line-tip")}
              onGo={() => {
                const s = store.getState();
                s.showManifest(playlist, line);
                s.showView("manifest");
              }}
            />
          )}
        </span>
      </div>
    </div>
  );
}

const dash = (): string => "—";

/** « Événements actifs à cette image » (`FrameData.events`, trouvés par l'alignement). */
export function EventsGroup({ frame, playlist }: { frame: FrameData; playlist: ManifestRef | null }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const events = frame.events ?? [];
  return (
    <Group id="events" titleId="data-group-events" count={formatInt(events.length, l)}>
      {events.length === 0 && <p className="dp-note">{t("data-events-none")}</p>}
      {events.map((e) => (
        <EventCard key={e.seq} e={e} playlist={playlist} />
      ))}
    </Group>
  );
}

/** Onglet « Manifeste » (aucune variante analysée) : manifeste maître et playlist choisie. */
export function ManifestGroups({ manifest }: { manifest: StructureNode }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const file = useApp((s) => s.session?.file ?? null);
  const target = useApp((s) => s.manifestTarget);
  const k = manifest.kind;
  const variants = ottNodes(manifest).filter((c) => c.kind.type === "variant");
  const renditions = ottNodes(manifest).filter((c) => c.kind.type === "rendition");
  const unreachable = variants.filter((c) => c.kind.type === "variant" && c.kind.error !== null).length;
  const live = k.type === "manifest" && k.live;
  const mpd = isDash(manifest);
  const encrypted = k.type === "manifest" && k.encrypted;
  const ref = target?.playlist ?? null;
  const chosen =
    ref === null || ref.type === "master"
      ? null
      : (ottNodes(manifest).find((c) =>
          ref.type === "variant"
            ? c.kind.type === "variant" && c.kind.variant === ref.variant
            : c.kind.type === "rendition" && c.kind.rendition === ref.rendition,
        ) ?? null);
  const ck = chosen?.kind;
  return (
    <>
      <Group id="manifest" titleId={mpd ? "data-group-manifest-dash" : "data-group-manifest"}>
        <KeyValue keyId="data-man-url" tipId={mpd ? "data-man-url-dash-tip" : "data-man-url-tip"} value={file === null ? dash() : file.path} raw />
        <KeyValue keyId="data-man-format" tipId="data-man-format-tip" value={k.type === "manifest" ? k.format.toUpperCase() : dash()} raw />
        <KeyValue
          keyId="data-man-type"
          tipId={mpd ? "data-man-type-dash-tip" : "data-man-type-tip"}
          value={t(live ? (mpd ? "data-man-live-dash" : "data-man-live") : mpd ? "data-man-vod-dash" : "data-man-vod")}
          mono={false}
        />
        <KeyValue
          keyId={mpd ? "data-man-video-reps" : "data-man-variants"}
          tipId={mpd ? "data-man-video-reps-tip" : "data-man-variants-tip"}
          value={t(mpd ? "data-man-reps-value" : "data-man-variants-value", { n: variants.length, count: n(variants.length), unreachable, failed: n(unreachable) })}
        />
        <KeyValue keyId={mpd ? "data-man-audio-reps" : "data-man-renditions"} tipId={mpd ? "data-man-audio-reps-tip" : "data-man-renditions-tip"} value={n(renditions.length)} />
        <KeyValue
          keyId="data-man-encryption"
          tipId={mpd ? "data-man-encryption-dash-tip" : "data-man-encryption-tip"}
          value={t(encrypted ? (mpd ? "data-man-encrypted-dash" : "data-man-encrypted") : "data-man-clear")}
          mono={false}
        />
      </Group>
      {ck?.type === "variant" && (
        <Group id="variant" titleId="data-group-variant">
          <KeyValue keyId="data-var-name" tipId="data-var-name-tip" value={variantLabel(ck, l) ?? t("tree-variant", { number: ck.variant + 1 })} raw />
          <KeyValue keyId="data-var-bandwidth" tipId="data-var-bandwidth-tip" value={ck.bandwidth === null ? dash() : `${bandwidthLabel(ck.bandwidth, l)} · ${n(ck.bandwidth)}`} />
          <KeyValue keyId="data-var-codecs" tipId="data-var-codecs-tip" value={ck.codecs ?? dash()} raw />
          <KeyValue keyId="data-var-listed" tipId="data-var-listed-tip" value={ck.listed_s === null ? dash() : durationLabel(ck.listed_s).text} />
          <KeyValue
            keyId="data-var-reconstructed"
            tipId="data-var-reconstructed-tip"
            value={ck.reconstructed === null ? dash() : n(ck.reconstructed)}
          />
          <KeyValue
            keyId="data-var-access"
            tipId="data-var-access-tip"
            value={ck.error === null ? t("data-var-reachable") : t("data-var-unreachable", { reason: ck.error })}
            mono={false}
          />
        </Group>
      )}
      {ck?.type === "rendition" && (
        <Group id="variant" titleId="data-group-rendition">
          <KeyValue keyId="data-rend-name" tipId="data-rend-name-tip" value={ck.name} raw />
          <KeyValue keyId="data-rend-kind" tipId="data-rend-kind-tip" value={t(`tree-rendition-${ck.kind}`)} mono={false} />
          <KeyValue keyId="data-rend-language" tipId="data-rend-language-tip" value={ck.language === null ? dash() : ck.language} raw />
          {ck.error != null && <KeyValue keyId="data-var-access" tipId="data-rend-access-tip" value={t("data-var-unreachable", { reason: ck.error })} mono={false} />}
        </Group>
      )}
    </>
  );
}
