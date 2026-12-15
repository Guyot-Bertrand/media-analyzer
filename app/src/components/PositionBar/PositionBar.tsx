// Barre de position (Thumbnails.dc.html, Indexation.dc.html) : le fichier entier ; partie indexée,
// partie non encore indexée hachurée et non cliquable (NAV.BAR.02), image courante, repères des
// erreurs (rouge) et avertissements (orange) cliquables (NAV.BAR.01). Un clic dans la partie
// indexée mène à l'image la plus proche de ce point.
import type { JSX, MouseEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { frameToPosition, positionToFrame, type MarkerBucket } from "./position";
import "./PositionBar.css";

const pct = (f: number): string => `${(f * 100).toFixed(3)}%`;

export function PositionBar({
  indexedFraction,
  indexing,
  total,
  presIdx,
  markers,
  markerTip,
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
  markerTip: (seq: number, count: number) => string;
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
          {markers.map((m, i) => (
            <Tooltip key={`${m.fraction}`} content={markerTip(m.seq, m.count)}>
              <button
                type="button"
                className={`posbar-marker posbar-marker-${m.severity}`}
                data-testid="posbar-marker"
                data-severity={m.severity}
                data-count={m.count}
                data-errors={m.errors}
                tabIndex={i === stop ? 0 : -1}
                data-fraction={m.fraction}
                aria-label={markerTip(m.seq, m.count)}
                style={{ left: pct(m.fraction) }}
                onClick={() => onMarker(m.seq)}
              >
                <span aria-hidden="true" />
              </button>
            </Tooltip>
          ))}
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
