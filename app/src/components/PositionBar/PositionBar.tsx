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
  markersError,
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
  /** Échec de la lecture des messages (repères incomplets). */
  markersError: string | null;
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
    ...(markersError === null ? [] : [t("bar-markers-failed", { reason: markersError })]),
  ].join("\n");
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
          {markers.map((m) => (
            <Tooltip key={`${m.fraction}`} content={markerTip(m.seq, m.count)}>
              <button
                type="button"
                className={`posbar-marker posbar-marker-${m.severity}`}
                data-testid="posbar-marker"
                data-severity={m.severity}
                data-count={m.count}
                data-fraction={m.fraction}
                aria-label={markerTip(m.seq, m.count)}
                style={{ left: pct(m.fraction) }}
                onClick={() => onMarker(m.seq)}
              >
                <span aria-hidden="true" />
              </button>
            </Tooltip>
          ))}
          {presIdx !== null && total > 0 && (
            <div
              className="posbar-cursor"
              data-testid="posbar-cursor"
              data-pres={presIdx}
              aria-hidden="true"
              style={{ left: pct(frameToPosition(presIdx, indexedFraction, total)) }}
            />
          )}
        </div>
      </Tooltip>
    </div>
  );
}
