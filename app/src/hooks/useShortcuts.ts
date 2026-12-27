// Raccourcis clavier globaux de l'écran principal (HANDOFF §4) : écoutés sur la fenêtre, inactifs
// quand le focus est dans un champ de saisie. Notation des touches : « Ctrl+Shift+O », « Alt+2 »,
// « F8 », « Ctrl+, » ; un chiffre se reconnaît à sa touche physique (rangée du haut ou pavé
// numérique), pour les claviers AZERTY où il demande Maj.
import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";

export interface Shortcut {
  keys: string;
  /** Exécution ; l'événement dit, par `repeat`, si la touche n'est qu'une répétition automatique. */
  run(e: KeyboardEvent): void;
  /** Raccourci actif (vrai si absent) ; `e` : la touche (élément d'origine, par exemple). */
  enabled?: (e: KeyboardEvent) => boolean;
}

const MODIFIERS = new Set(["Ctrl", "Alt", "Shift"]);

/** Vrai si l'événement correspond exactement à `keys` (modificateurs compris). */
export function matchesKeys(keys: string, e: KeyboardEvent): boolean {
  const parts = keys.split(/\+(?!$)/);
  const key = parts.at(-1) ?? "";
  const mods = new Set(parts.slice(0, -1));
  for (const m of mods) {
    if (!MODIFIERS.has(m)) return false;
  }
  if (
    mods.has("Ctrl") !== e.ctrlKey ||
    mods.has("Alt") !== e.altKey ||
    mods.has("Shift") !== e.shiftKey ||
    e.metaKey
  ) {
    return false;
  }
  if (/^[0-9]$/.test(key)) return e.code === `Digit${key}` || e.code === `Numpad${key}`;
  if (/^[A-Z]$/.test(key)) return e.code === `Key${key}` || e.key.toUpperCase() === key;
  return e.key === key;
}

/** Vrai si le focus est dans un champ où le clavier sert à saisir. */
function typing(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  if (!(target instanceof HTMLInputElement)) return false;
  return !["button", "checkbox", "radio", "range", "submit", "reset", "color", "file"].includes(
    target.type,
  );
}

/**
 * Vrai si un dialogue modal est ouvert (`aria-modal="true"`, `<dialog>` modal) ou si la touche
 * vient d'un élément inerte (coque derrière le dialogue) : les raccourcis de l'écran principal se
 * taisent.
 */
function blockedByModal(target: EventTarget | null): boolean {
  if (document.querySelector('[aria-modal="true"], dialog[open]:modal') !== null) return true;
  return target instanceof Element && target.closest("[inert]") !== null;
}

/**
 * Raccourcis actifs tant que le composant est monté, et qu'aucun dialogue modal n'est ouvert. La
 * liste peut changer à chaque rendu (elle est relue à chaque touche) ; le premier raccourci reconnu
 * et actif est exécuté, et l'action par défaut du navigateur est empêchée.
 *
 * `scope` (vue Boîtes, M8b) : raccourcis d'une vue, actifs seulement quand le focus est dans son
 * élément ; écoutés sur lui, ils passent avant ceux de la fenêtre (même touche ailleurs : celle de
 * la fenêtre, par exemple `Ctrl+G` de l'image).
 */
export function useShortcuts(list: Shortcut[], scope?: RefObject<HTMLElement | null>): void {
  const current = useRef(list);
  // Mise à jour synchrone après le rendu (avant toute touche suivante) : un effet passif pouvait
  // laisser une touche exécuter le gestionnaire du rendu précédent sous charge.
  useLayoutEffect(() => {
    current.current = list;
  });
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.defaultPrevented || typing(e.target) || blockedByModal(e.target)) return;
      const hit = current.current.find((s) => matchesKeys(s.keys, e) && (s.enabled?.(e) ?? true));
      if (hit === undefined) return;
      e.preventDefault();
      hit.run(e);
    };
    const target: HTMLElement | Window | null = scope === undefined ? window : scope.current;
    if (target === null) return;
    target.addEventListener("keydown", onKey as EventListener);
    return () => target.removeEventListener("keydown", onKey as EventListener);
  }, [scope]);
}

/** Notation affichée d'un raccourci : « Shift » traduit (« Maj » en français). */
export function shortcutLabel(keys: string, shift: string, enter = "Enter"): string {
  return keys
    .split(/\+(?!$)/)
    .map((k) => (k === "Shift" ? shift : k === "Enter" ? enter : k))
    .join("+");
}
