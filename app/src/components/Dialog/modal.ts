// Convention modale commune à tous les dialogues (revue finale V-I5) :
// - rendus sous <body> (portail), `aria-modal` ;
// - tant qu'un dialogue est monté (`useModal`), l'écran derrière (coque principale ou écran
//   d'accueil, `useAnyModal`) est inerte : ni focus, ni clic, ni raccourci ;
// - focus sur l'élément d'entrée à l'ouverture, rendu à l'élément d'origine à la fermeture s'il est
//   encore dans le document ;
// - tabulation gardée dans le dialogue (`trapTab`).
import { useEffect, useSyncExternalStore, type KeyboardEvent } from "react";

const FOCUSABLE =
  "input:not([disabled]), select:not([disabled]), textarea:not([disabled]), button:not([disabled]), a[href], [tabindex='0'], summary";

/**
 * Garde la tabulation dans `root` : Tab sur le dernier élément focalisable revient au premier,
 * Maj+Tab sur le premier va au dernier. Un bouton radio non coché n'est pas un arrêt de tabulation
 * (le groupe en a un seul), ni un élément hors de l'ordre de tabulation (`tabindex=-1`). Rend vrai
 * si la touche a été traitée.
 */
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

/**
 * Rend le focus à `before` s'il est encore un élément du document. Encore dans un écran inerte (le
 * compte des dialogues se met à jour après la fermeture), le focus est rendu dès que l'écran ne
 * l'est plus : `focus()` sur un élément inerte est sans effet. L'observateur est déconnecté dès
 * que l'écran redevient actif, ou s'il est retiré du document.
 */
export function restoreFocus(before: Element | null): void {
  if (!(before instanceof HTMLElement) || !before.isConnected) return;
  const inert = before.closest("[inert]");
  if (inert === null) {
    before.focus();
    return;
  }
  const watch = new MutationObserver(() => {
    // Écran inerte démonté avant de redevenir actif : plus rien à attendre.
    if (!inert.isConnected) {
      watch.disconnect();
      return;
    }
    if (inert.hasAttribute("inert")) return;
    watch.disconnect();
    // Le focus a pu aller ailleurs entre-temps (autre dialogue, clic) : seul un focus perdu revient.
    const active = document.activeElement;
    if (before.isConnected && (active === null || active === document.body)) before.focus();
  });
  watch.observe(inert, { attributes: true, attributeFilter: ["inert"] });
  // Retrait de l'écran (ou d'un de ses ancêtres) : vu par les changements d'enfants du document.
  watch.observe(document, { childList: true, subtree: true });
}

// Dialogues montés (compte partagé par toute l'interface).
let open = 0;
const listeners = new Set<() => void>();
const notify = (): void => listeners.forEach((l) => l());
const subscribe = (l: () => void): (() => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

/** Le dialogue appelant est modal tant qu'il est monté : l'écran derrière est inerte. */
export function useModal(): void {
  useEffect(() => {
    open += 1;
    notify();
    return () => {
      open -= 1;
      notify();
    };
  }, []);
}

/** Un dialogue modal est-il monté ? (écrans qui se rendent inertes derrière lui.) */
export function useAnyModal(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => open > 0,
    () => false,
  );
}
