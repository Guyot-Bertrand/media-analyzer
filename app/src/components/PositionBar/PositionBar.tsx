// Barre de position (Thumbnails.dc.html, Indexation.dc.html) : le fichier entier ; partie indexée,
// partie non encore indexée hachurée et non cliquable (NAV.BAR.02), image courante, repères des
// erreurs (rouge) et avertissements (orange) cliquables (NAV.BAR.01). Un clic dans la partie
// indexée mène à l'image la plus proche de ce point.
//
// Variante OTT (Thumbnails.dc.html, UI.SEG.MARKS.01, HLS.RECON.07) : zones des segments
// reconstitués teintées (style d'origine « reconstitué »), limites de segment en traits fins (un
// seul tracé, borné à une case par 1/2000 de la barre ; un clic à moins de 3 px d'une limite mène au
// début du segment qui suit), losanges des cases d'événements au-dessus de la barre (clic : premier
// événement de la case). Les losanges sont une barre d'outils à un seul arrêt de tabulation (←, →,
// Début, Fin entre eux). Un événement non placé n'a pas de case (le moteur ne la rend pas). MPD : un
// trait épais au début de chaque Period après la première (DASH.PERIOD.01).
import type { OttEventBucket, PeriodMark } from "@contract";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type FocusEvent, type JSX, type KeyboardEvent, type MouseEvent } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { MARK_BUCKETS, boundaryCases, frameToPosition, nearestBoundary, positionToFrame, type MarkerBucket } from "./position";
import "./PositionBar.css";

const pct = (f: number): string => `${(f * 100).toFixed(3)}%`;

/**
 * Repère : ne se rend à nouveau que si le repère, son texte ou son arrêt de tabulation changent,
 * pas à chaque pas du curseur.
 */
const Marker = memo(function Marker({
  marker: m,
  label,
  isStop,
  onMarker,
}: {
  marker: MarkerBucket;
  label: string;
  isStop: boolean;
  onMarker: (seq: number) => void;
}): JSX.Element {
  return (
    <Tooltip content={label}>
      <button
        type="button"
        className={`posbar-marker posbar-marker-${m.severity}`}
        data-testid="posbar-marker"
        data-severity={m.severity}
        data-count={m.count}
        data-errors={m.errors}
        tabIndex={isStop ? 0 : -1}
        data-fraction={m.fraction}
        aria-label={label}
        style={{ marginLeft: `calc(${pct(m.fraction)} - 3px)` }}
        onClick={() => onMarker(m.seq)}
      >
        <span aria-hidden="true" />
      </button>
    </Tooltip>
  );
});

/**
 * Tous les repères, dans une couche isolée (`contain`, `PositionBar.css`) : jusqu'à 2 000 éléments, que le
 * déplacement du curseur ne doit ni rendre à nouveau, ni remettre en page, ni repeindre.
 */
const Markers = memo(function Markers({
  markers,
  labels,
  stop,
  onMarker,
}: {
  markers: readonly MarkerBucket[];
  labels: ReadonlyMap<number, string>;
  /** Rang du repère qui porte l'arrêt de tabulation, -1 sans repère. */
  stop: number;
  onMarker: (seq: number) => void;
}): JSX.Element {
  return (
    <div className="posbar-markers" data-testid="posbar-markers">
      {markers.map((m, i) => (
        <Marker key={`${m.fraction}`} marker={m} label={labels.get(m.seq) ?? ""} isStop={i === stop} onMarker={onMarker} />
      ))}
    </div>
  );
});

/** Marques OTT de la barre (`ott_marks`, fractions par octet de la ressource virtuelle). */
export interface OttMarksView {
  boundaries: readonly number[];
  events: readonly OttEventBucket[];
  reconstructed: readonly (readonly [number, number])[];
  /** MPD : débuts de Period, aussi des limites de segment (vide pour une seule Period). */
  periods?: readonly PeriodMark[] | null;
}

/** Distance (px) en deçà de laquelle un clic vise une limite de segment. */
const BOUNDARY_HIT_PX = 3;

/** Losange d'une case d'événements : rendu à nouveau seulement si la case ou son arrêt changent. */
const EventMark = memo(function EventMark({
  bucket: b,
  label,
  isStop,
  onEvent,
}: {
  bucket: OttEventBucket;
  label: string;
  isStop: boolean;
  onEvent: (seq: number) => void;
}): JSX.Element {
  return (
    <Tooltip content={label}>
      <button
        type="button"
        className="posbar-event"
        data-testid="posbar-event"
        data-seq={b.seq}
        data-count={b.count}
        data-fraction={b.fraction}
        data-manifest={b.manifest || undefined}
        tabIndex={isStop ? 0 : -1}
        aria-label={label}
        style={{ left: pct(b.fraction) }}
        onClick={() => onEvent(b.seq)}
      >
        <svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true">
          <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" />
        </svg>
      </button>
    </Tooltip>
  );
},
// Case comparée par ses champs : une relecture d'`ott_marks` (nouveaux objets, mêmes cases) ne rend
// à nouveau aucun losange.
(a, b) =>
  a.label === b.label &&
  a.isStop === b.isStop &&
  a.onEvent === b.onEvent &&
  a.bucket.seq === b.bucket.seq &&
  a.bucket.count === b.bucket.count &&
  a.bucket.fraction === b.bucket.fraction &&
  a.bucket.manifest === b.bucket.manifest);

/** Rangée des losanges, isolée comme les repères (`contain`) : le curseur n'y touche pas. */
const EventRow = memo(function EventRow({
  events,
  labels,
  stop,
  onEvent,
}: {
  events: readonly OttEventBucket[];
  labels: readonly string[];
  stop: number;
  onEvent: (seq: number) => void;
}): JSX.Element {
  const t = useT();
  // Losange atteint au clavier : il garde l'arrêt de tabulation tant que les marques ne changent pas.
  const [kbd, setKbd] = useState<{ events: readonly OttEventBucket[]; index: number } | null>(null);
  const shown = kbd !== null && kbd.events === events && kbd.index < events.length ? kbd.index : stop;
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button.posbar-event")];
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const last = buttons.length - 1;
    const to =
      e.key === "ArrowRight" ? Math.min(last, at + 1) : e.key === "ArrowLeft" ? Math.max(0, at - 1) : e.key === "Home" ? 0 : e.key === "End" ? last : null;
    if (to === null) return;
    // Flèches gardées par la rangée : jamais la navigation d'image de la barre de vignettes.
    e.preventDefault();
    buttons[to]?.focus();
  };
  // Losange qui reçoit le focus (clavier ou clic) : il devient l'arrêt de tabulation.
  const onFocus = (e: FocusEvent<HTMLDivElement>): void => {
    const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button.posbar-event")];
    const at = buttons.indexOf(e.target as unknown as HTMLButtonElement);
    if (at >= 0 && (kbd?.events !== events || kbd.index !== at)) setKbd({ events, index: at });
  };
  return (
    <div className="posbar-events" role="toolbar" aria-label={t("bar-events")} data-testid="posbar-events" onKeyDown={onKeyDown} onFocus={onFocus}>
      {events.map((b, i) => (
        <EventMark key={b.fraction} bucket={b} label={labels[i] ?? ""} isStop={i === shown} onEvent={onEvent} />
      ))}
    </div>
  );
});

/** Zones reconstituées et limites de segment : un tracé, rendu seulement quand les marques changent. */
const SegmentLayer = memo(function SegmentLayer({ marks }: { marks: OttMarksView }): JSX.Element {
  const cases = useMemo(() => boundaryCases(marks.boundaries), [marks.boundaries]);
  const path = useMemo(() => cases.map((k) => `M${k} 0V1`).join(""), [cases]);
  return (
    <div className="posbar-segments" aria-hidden="true">
      {marks.reconstructed.map(([a, b]) => (
        <div
          key={a}
          className="posbar-recon"
          data-testid="posbar-recon"
          data-from={a}
          data-to={b}
          style={{ left: pct(a), width: pct(Math.max(0, b - a)) }}
        />
      ))}
      <svg
        className="posbar-bounds"
        data-testid="posbar-bounds"
        data-count={marks.boundaries.length}
        data-drawn={cases.length}
        viewBox={`0 0 ${MARK_BUCKETS} 1`}
        preserveAspectRatio="none"
      >
        <path d={path} vectorEffect="non-scaling-stroke" />
      </svg>
      {marks.periods?.map((p) => (
        <div key={p.period} className="posbar-period" data-testid="posbar-period" data-period={p.period} style={{ left: pct(p.fraction) }} />
      ))}
    </div>
  );
});

export function PositionBar({
  indexedFraction,
  indexing,
  total,
  presIdx,
  markers,
  markerLabels,
  markersNote,
  cursorFraction = null,
  onFrame,
  onMarker,
  ottMarks = null,
  onEvent,
  onSegment,
}: {
  /** Part indexée du fichier (0 à 1) ; 1 une fois l'index complet. */
  indexedFraction: number;
  /** Indexation pas finie : le reste de la barre est hachuré. */
  indexing: boolean;
  /** Images publiées de la piste. */
  total: number;
  presIdx: number | null;
  markers: readonly MarkerBucket[];
  /** Texte de chaque repère (clé : son `seq`), calculé hors de la barre. */
  markerLabels: ReadonlyMap<number, string>;
  /** Repères incomplets (lecture en échec, messages au-delà de ceux lus), dit dans l'infobulle. */
  markersNote: string | null;
  /**
   * Position de l'image courante dans le fichier (octet de l'image / taille), à l'échelle des
   * repères ; `null` : à l'échelle des images (comme le clic).
   */
  cursorFraction?: number | null;
  onFrame: (presIdx: number) => void;
  onMarker: (seq: number) => void;
  /** Marques d'une variante OTT (`ott_marks`) ; `null` hors OTT. */
  ottMarks?: OttMarksView | null;
  /** Clic sur un losange : premier événement (`seq`) de sa case. */
  onEvent?: (seq: number) => void;
  /** Clic sur une limite de segment : rang (à partir de 0) du segment qui y commence. */
  onSegment?: (index: number) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const latestEvent = useRef(onEvent);
  useEffect(() => {
    latestEvent.current = onEvent;
  });
  const eventClick = useCallback((seq: number): void => latestEvent.current?.(seq), []);
  const events = ottMarks?.events;
  // Textes des losanges : traduits une fois par jeu de marques, pas à chaque image.
  const eventLabels = useMemo(
    () =>
      (events ?? []).map((b) =>
        t(b.manifest ? "bar-event-manifest" : "bar-event", { n: b.count, count: formatInt(b.count, l) }),
      ),
    [events, t, l],
  );
  // Identité stable d'un rendu à l'autre, qui appelle toujours la dernière `onMarker`.
  const latest = useRef(onMarker);
  useEffect(() => {
    latest.current = onMarker;
  });
  const markerClick = useCallback((seq: number): void => latest.current(seq), []);
  const onClick = (e: MouseEvent<HTMLDivElement>): void => {
    // Un repère garde son propre clic.
    if ((e.target as Element).closest("button") !== null) return;
    const r = e.currentTarget.getBoundingClientRect();
    if (ottMarks !== null && onSegment !== undefined && r.width > 0) {
      const near = nearestBoundary(ottMarks.boundaries, (e.clientX - r.left) / r.width);
      // Limite visée : début du segment qui la suit (rang de la limite + 1).
      if (near !== null && Math.abs(near.fraction * r.width - (e.clientX - r.left)) <= BOUNDARY_HIT_PX) {
        onSegment(near.index + 1);
        return;
      }
    }
    const pres = positionToFrame(e.clientX - r.left, r.width, indexedFraction, total);
    if (pres !== null) onFrame(pres);
  };
  const tip = [
    t("bar-tip"),
    ...(ottMarks === null ? [] : [t("bar-ott-tip")]),
    ...((ottMarks?.periods?.length ?? 0) > 0 ? [t("bar-period-tip")] : []),
    ...(indexing ? [t("bar-not-indexed")] : []),
    ...(markersNote === null ? [] : [markersNote]),
  ].join("\n");
  const cursorAt = presIdx === null || total <= 0 ? null : (cursorFraction ?? frameToPosition(presIdx, indexedFraction, total));
  // Un seul arrêt de tabulation parmi les repères : le plus proche du curseur (F8 parcourt les autres).
  let stop = -1;
  markers.forEach((m, i) => {
    const best = markers[stop];
    if (best === undefined || Math.abs(m.fraction - (cursorAt ?? 0)) < Math.abs(best.fraction - (cursorAt ?? 0))) stop = i;
  });
  // Un seul arrêt de tabulation parmi les losanges : le plus proche du curseur, puis le dernier
  // atteint au clavier (`EventRow`).
  let evStop = -1;
  (events ?? []).forEach((b, i) => {
    const best = events?.[evStop];
    if (best === undefined || Math.abs(b.fraction - (cursorAt ?? 0)) < Math.abs(best.fraction - (cursorAt ?? 0))) evStop = i;
  });
  const bar = (
    <Tooltip content={tip}>
      <div
        className="posbar"
        data-testid="posbar"
        data-total={total}
        role="group"
        aria-label={t("bar-label")}
        onClick={onClick}
      >
        <div className="posbar-indexed" style={{ width: pct(indexing ? indexedFraction : 1) }} />
        {ottMarks !== null && <SegmentLayer marks={ottMarks} />}
        {indexing && (
          <>
            <div
              className="posbar-unindexed"
              data-testid="posbar-unindexed"
              style={{ left: pct(indexedFraction), right: 0 }}
            />
            <div className="posbar-front" style={{ left: pct(indexedFraction) }} />
          </>
        )}
        <Markers markers={markers} labels={markerLabels} stop={stop} onMarker={markerClick} />
        {presIdx !== null && cursorAt !== null && (
          <div
            className="posbar-cursor"
            data-testid="posbar-cursor"
            data-pres={presIdx}
            aria-hidden="true"
            style={{ left: pct(cursorAt) }}
          />
        )}
      </div>
    </Tooltip>
  );
  if (ottMarks !== null) {
    return (
      <div className="posbar-row posbar-row-ott">
        <div className={ottMarks.periods == null ? "posbar-stack" : "posbar-stack posbar-stack-mpd"}>
          <EventRow events={ottMarks.events} labels={eventLabels} stop={evStop} onEvent={eventClick} />
          {bar}
        </div>
      </div>
    );
  }
  return <div className="posbar-row">{bar}</div>;
}
