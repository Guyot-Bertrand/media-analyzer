// Tabulation gardée dans un dialogue modal : Tab sur le dernier élément focalisable revient au
// premier, Maj+Tab sur le premier va au dernier. Un bouton radio non coché n'est pas un arrêt de
// tabulation (le groupe en a un seul), ni un élément hors de l'ordre de tabulation (`tabindex=-1`).
import type { KeyboardEvent } from "react";

const FOCUSABLE = "input:not([disabled]), select:not([disabled]), button:not([disabled]), [tabindex='0'], summary";

/** Garde la tabulation dans `root` ; rend vrai si la touche a été traitée. */
export function trapTab(e: KeyboardEvent<HTMLElement>, root: HTMLElement | null): boolean {
  if (e.key !== "Tab" || root === null) return false;
  const focusable = [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (el) => el.tabIndex >= 0 && !(el instanceof HTMLInputElement && el.type === "radio" && !el.checked),
  );
  const first = focusable[0];
  const last = focusable.at(-1);
  if (e.shiftKey && document.activeElement === first) {
    e.preventDefault();
    last?.focus();
    return true;
  }
  if (!e.shiftKey && document.activeElement === last) {
    e.preventDefault();
    first?.focus();
    return true;
  }
  return false;
}
