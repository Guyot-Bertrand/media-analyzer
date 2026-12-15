// LED d'état (Led.dc.html) : forme et couleur, jamais la couleur seule (UI.STATE.01) — disque +
// coche (ok), triangle + ! (warn), octogone + × (err), cercle i (info), anneau (run), pointillés
// (off). Couleurs : variables du thème.
import type { JSX } from "react";
import "./Led.css";

export type LedState = "ok" | "warn" | "err" | "info" | "run" | "off";

/** Les six états, dans l'ordre de la maquette. */
export const LED_STATES: readonly LedState[] = ["ok", "warn", "err", "info", "run", "off"];

/** Identifiant Fluent du nom de chaque état (libellé par défaut d'une LED). */
export const LED_LABEL_IDS: Record<LedState, string> = {
  ok: "led-ok",
  warn: "led-warn",
  err: "led-err",
  info: "led-info",
  run: "led-run",
  off: "led-off",
};

function Glyph({ state }: { state: LedState }): JSX.Element {
  switch (state) {
    case "ok":
      return (
        <>
          <circle cx="6" cy="6" r="5.5" fill="var(--ok)" />
          <path
            d="M3.3 6.2l1.8 1.8 3.6-3.8"
            fill="none"
            stroke="var(--led-glyph)"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "warn":
      return (
        <>
          <path
            d="M6 0.6l5.6 10.2H0.4z"
            fill="var(--warn)"
            stroke="var(--warn)"
            strokeWidth="0.8"
            strokeLinejoin="round"
          />
          <path d="M6 4.2v3" stroke="var(--led-glyph)" strokeWidth="1.5" strokeLinecap="round" />
          <circle cx="6" cy="9" r="0.85" fill="var(--led-glyph)" />
        </>
      );
    case "err":
      return (
        <>
          <path d="M3.6 0.4h4.8l3.2 3.2v4.8l-3.2 3.2H3.6L0.4 8.4V3.6z" fill="var(--err)" />
          <path d="M4 4l4 4M8 4l-4 4" stroke="var(--led-glyph)" strokeWidth="1.6" strokeLinecap="round" />
        </>
      );
    case "info":
      return (
        <>
          <circle cx="6" cy="6" r="5" fill="none" stroke="var(--text-3)" strokeWidth="1.3" />
          <path d="M6 5.4v3.2" stroke="var(--text-3)" strokeWidth="1.4" strokeLinecap="round" />
          <circle cx="6" cy="3.6" r="0.8" fill="var(--text-3)" />
        </>
      );
    case "run":
      return (
        <>
          <circle cx="6" cy="6" r="4.6" fill="none" stroke="var(--led-run-track)" strokeWidth="1.8" />
          <path
            d="M6 1.4a4.6 4.6 0 0 1 4.6 4.6"
            fill="none"
            stroke="var(--accent)"
            strokeWidth="1.8"
            strokeLinecap="round"
          />
        </>
      );
    case "off":
      return (
        <circle
          cx="6"
          cy="6"
          r="4.8"
          fill="none"
          stroke="var(--text-disabled)"
          strokeWidth="1.3"
          strokeDasharray="2 1.6"
        />
      );
  }
}

/** LED de `size` px (12 par défaut), nommée `label` pour les technologies d'assistance. */
export function Led({ state, size = 12, label }: { state: LedState; size?: number; label: string }): JSX.Element {
  return (
    <span className="led" role="img" aria-label={label} data-state={state} style={{ width: size, height: size }}>
      <svg width={size} height={size} viewBox="0 0 12 12" aria-hidden="true">
        <Glyph state={state} />
      </svg>
    </span>
  );
}
