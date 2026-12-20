// Bouton de navigation de la barre des vignettes (début, I précédente, précédente ; suivante, I
// suivante, fin) : icône, info-bulle et raccourci affiché.
import type { NavTarget } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";

export type ButtonId = "first" | "prev_intra" | "prev" | "next" | "next_intra" | "last";

/** Raccourci de chaque bouton (notation de `useShortcuts`) et sa notation affichée. */
export const BUTTON_KEYS: Record<ButtonId, { keys: string; label: string }> = {
  first: { keys: "Home", label: "key-home" },
  prev_intra: { keys: "Ctrl+ArrowLeft", label: "key-ctrl-left" },
  prev: { keys: "ArrowLeft", label: "key-left" },
  next: { keys: "ArrowRight", label: "key-right" },
  next_intra: { keys: "Ctrl+ArrowRight", label: "key-ctrl-right" },
  last: { keys: "End", label: "key-end" },
};

/** Raccourcis de « Aller à » et de l'erreur suivante / précédente (barre d'outils, vignettes, aide). */
export const GOTO_SHORTCUT = "Ctrl+G";
export const NEXT_ISSUE_SHORTCUT = "F8";
export const PREV_ISSUE_SHORTCUT = "Shift+F8";

export const ICONS: Record<ButtonId, string> = {
  first: "M6 5v14M18 6l-7 6 7 6",
  prev_intra: "M15 6l-6 6 6 6",
  prev: "M15 6l-6 6 6 6",
  next: "M9 6l6 6-6 6",
  next_intra: "M9 6l6 6-6 6",
  last: "M18 5v14M6 6l7 6-7 6",
};

export function NavButton({
  id,
  target,
  enabled,
  onGo,
}: {
  id: ButtonId;
  /** Cible du moteur ; `undefined` tant qu'elle n'est pas connue. */
  target: NavTarget | undefined;
  /** Navigation possible (session prête, image courante connue). */
  enabled: boolean;
  onGo: (target: NavTarget | undefined) => void;
}): JSX.Element {
  const t = useT();
  const on = enabled && target?.type === "frame";
  const intra = id === "prev_intra" || id === "next_intra";
  const icon = (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={ICONS[id]} />
    </svg>
  );
  const forward = id === "next" || id === "next_intra" || id === "last";
  return (
    <Tooltip content={t(`nav-${id.replace("_", "-")}-tip`)} shortcut={t(BUTTON_KEYS[id].label)}>
      <button
        type="button"
        className="nav-button mono"
        data-testid={`nav-${id}`}
        aria-label={t(`nav-${id.replace("_", "-")}`)}
        aria-disabled={!on || undefined}
        onClick={on ? () => onGo(target) : undefined}
      >
        {!forward && icon}
        {intra && <span translate="no">I</span>}
        {forward && icon}
      </button>
    </Tooltip>
  );
}
