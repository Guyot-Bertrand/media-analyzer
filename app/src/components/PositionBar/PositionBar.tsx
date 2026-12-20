// Barre de position (Thumbnails.dc.html, Indexation.dc.html) : le fichier entier ; partie indexée,
// partie non encore indexée hachurée et non cliquable (NAV.BAR.02), image courante, repères des
// erreurs (rouge) et avertissements (orange) cliquables (NAV.BAR.01). Un clic dans la partie
// indexée mène à l'image la plus proche de ce point.
import { memo, useCallback, useEffect, useRef, type JSX, type MouseEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { frameToPosition, positionToFrame, type MarkerBucket } from "./position";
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
}): JSX.Element {
  const t = useT();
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
    const pres = positionToFrame(e.clientX - r.left, r.width, indexedFraction, total);
    if (pres !== null) onFrame(pres);
  };
  const tip = [
    t("bar-tip"),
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
  return (
    <div className="posbar-row">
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
    </div>
  );
}
