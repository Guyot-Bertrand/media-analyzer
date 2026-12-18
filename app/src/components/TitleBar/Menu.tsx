// Menu déroulant de la barre de menus : bouton à `aria-haspopup`, liste `role="menu"` ; flèches
// bas sur le bouton ouvre, flèches haut/bas entre les entrées, Échap ferme et rend le focus au
// bouton, clic ailleurs ou focus sorti du menu (Tab) ferme. Sous WebKit, un clic ne donne pas le
// focus au bouton cliqué : l'entrée focalisée le perd sans `relatedTarget` ; pendant un appui dans
// le menu, cette perte ne ferme pas (le clic qui suit lance l'entrée ou referme le menu).
import { useEffect, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { shortcutLabel } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";

export interface MenuItem {
  id: string;
  label: string;
  /** Infobulle de l'entrée. */
  tip: string;
  shortcut?: string;
  /** Case cochée (`menuitemcheckbox`) ; absent : entrée simple. */
  checked?: boolean;
  /** Entrée inactive (sans effet) : focalisable, infobulle lisible, ni action ni fermeture. */
  disabled?: boolean;
  run(): void;
}

export function Menu({
  label,
  tip,
  items,
  trigger,
}: {
  label: string;
  tip: string;
  /** Entrées ; aucune : menu inactif (rien à proposer pour l'instant). */
  items: MenuItem[];
  /**
   * Bouton autre que celui de la barre de menus (bouton de la barre d'outils) : classe, contenu
   * (le libellé reste son nom accessible), identifiant de test.
   */
  trigger?: { className: string; content: ReactNode; testId?: string };
}): JSX.Element {
  const t = useT();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  /** Appui du pointeur en cours dans le menu (de `mousedown` à `mouseup`). */
  const pressed = useRef(false);
  const empty = items.length === 0;

  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>('[role^="menuitem"]')?.focus();
    const onDown = (e: MouseEvent): void => {
      if (!(e.target instanceof Node) || !root.current?.contains(e.target)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => {
    // Fin de l'appui, où que le pointeur soit relâché ; aussi quand le `mouseup` n'atteint pas le
    // document (relâché hors de la fenêtre, qui perd le focus) ou que l'appui est annulé.
    const onUp = (): void => {
      pressed.current = false;
    };
    document.addEventListener("mouseup", onUp);
    document.addEventListener("pointercancel", onUp);
    window.addEventListener("blur", onUp);
    return () => {
      document.removeEventListener("mouseup", onUp);
      document.removeEventListener("pointercancel", onUp);
      window.removeEventListener("blur", onUp);
    };
  }, []);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (!open) {
      // Flèche bas sur le bouton : ouvre le menu (le focus va à la première entrée).
      if (e.key === "ArrowDown" && e.target === button.current && !empty) {
        e.preventDefault();
        setOpen(true);
      }
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      setOpen(false);
      button.current?.focus();
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const entries = [...(root.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]') ?? [])];
    const i = entries.indexOf(document.activeElement as HTMLElement);
    const step = e.key === "ArrowDown" ? 1 : -1;
    entries[(i + step + entries.length) % entries.length]?.focus();
  };

  return (
    <div
      ref={root}
      className="menu"
      onKeyDown={onKeyDown}
      onMouseDown={() => {
        pressed.current = true;
      }}
      onBlur={(e) => {
        const to = e.relatedTarget;
        if (to instanceof Node) {
          // Focus sorti du menu (Tab, clic sur un élément focalisable ailleurs) : menu fermé.
          if (!root.current?.contains(to)) setOpen(false);
          return;
        }
        // Focus parti sans destination : fermé, sauf pendant un appui dans le menu (WebKit).
        // Un clic ailleurs ferme par `mousedown` sur le document.
        if (!pressed.current) setOpen(false);
      }}
    >
      <Tooltip content={tip}>
        <button
          ref={button}
          type="button"
          className={trigger?.className ?? "menu-button"}
          aria-label={trigger === undefined ? undefined : label}
          aria-haspopup="menu"
          aria-expanded={open}
          aria-disabled={empty || undefined}
          data-testid={trigger?.testId}
          onClick={() => {
            if (!empty) setOpen((o) => !o);
          }}
        >
          {trigger?.content ?? label}
        </button>
      </Tooltip>
      {open && (
        <div role="menu" aria-label={label} className="menu-list">
          {items.map((item) => (
            <Tooltip key={item.id} content={item.tip} {...(item.shortcut ? { shortcut: item.shortcut } : {})}>
              <button
                type="button"
                role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
                aria-checked={item.checked}
                aria-disabled={item.disabled || undefined}
                tabIndex={-1}
                className="menu-item"
                onClick={() => {
                  if (item.disabled === true) return;
                  setOpen(false);
                  // Le focus revient au bouton du menu avant l'action : un dialogue ouvert par l'entrée
                  // le lui rend à sa fermeture.
                  button.current?.focus();
                  item.run();
                }}
              >
                <span className="menu-check" aria-hidden="true" />
                <span className="menu-item-label">{item.label}</span>
                {item.shortcut !== undefined && (
                  <span className="menu-item-keys mono">{shortcutLabel(item.shortcut, t("key-shift"))}</span>
                )}
              </button>
            </Tooltip>
          ))}
        </div>
      )}
    </div>
  );
}
