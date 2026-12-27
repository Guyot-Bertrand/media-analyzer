// Infobulle (Systeme.dc.html) : texte explicatif et raccourci rappelé, ouverte au survol et au
// focus de l'élément, fermée par Échap. Le texte est aussi porté par l'élément (`data-tip`), et
// l'infobulle ouverte le décrit (`aria-describedby`).
import {
  cloneElement,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type FocusEvent,
  type JSX,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
} from "react";
import { createPortal } from "react-dom";
import { shortcutLabel } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import "./Tooltip.css";

/** Événement émis à l'ouverture d'une infobulle (détail : son identifiant). */
const OPEN_EVENT = "ma-tooltip-open";

/** Écart entre l'élément et l'infobulle, et marge au bord de la fenêtre (px). */
const GAP = 6;
/** Largeur maximale de l'infobulle (Systeme.dc.html), pour la garder dans la fenêtre. */
const MAX_WIDTH = 300;
/** Hauteur réservée au moins sous l'élément ; en deçà, l'infobulle s'ouvre au-dessus. */
const ROOM_BELOW = 72;

interface ChildProps {
  "data-tip"?: string;
  "aria-describedby"?: string;
  onMouseEnter?: (e: MouseEvent<HTMLElement>) => void;
  onMouseLeave?: (e: MouseEvent<HTMLElement>) => void;
  onMouseDownCapture?: (e: MouseEvent<HTMLElement>) => void;
  onFocusCapture?: (e: FocusEvent<HTMLElement>) => void;
  onBlurCapture?: (e: FocusEvent<HTMLElement>) => void;
  onKeyDown?: (e: KeyboardEvent<HTMLElement>) => void;
}

/** Élément sur lequel le pointeur vient d'appuyer : le focus qu'il reçoit n'est pas un focus clavier. */
const press: { target: EventTarget | null } = { target: null };
function markPress(target: EventTarget): void {
  press.target = target;
}
/** Élément qui reçoit le focus d'un lien, sans que son infobulle couvre ce que le lien montre. */
const quiet: { target: EventTarget | null } = { target: null };
/** Donne le focus à `target` sans ouvrir son infobulle. */
export function focusQuietly(target: HTMLElement, options?: FocusOptions): void {
  quiet.target = target;
  target.focus(options);
  quiet.target = null;
}
/** Ferme l'infobulle ouverte (l'action de son élément montre autre chose, qu'elle couvrirait). */
export function closeTooltips(): void {
  window.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail: "" }));
}
/** Vrai si `target` reçoit le focus d'un appui du pointeur (l'appui est consommé). */
function takePress(target: EventTarget): boolean {
  const pressed = press.target === target;
  press.target = null;
  return pressed;
}

/** Côté de l'infobulle : sous l'élément (au-dessus faute de place), ou à sa droite. */
export type TooltipSide = "below" | "end";

/**
 * Position fixe de l'infobulle, haute de `height`, d'après la boîte de l'élément. `end` (élément d'une
 * liste verticale) : à droite de l'élément, à sa hauteur (son bas près du bas de la fenêtre), pour ne
 * pas couvrir l'élément suivant ; sous l'élément faute de place à droite. Jamais coupée : trop haute
 * pour un côté, elle s'ouvre de l'autre ; trop haute pour les deux, elle remonte sur l'élément.
 */
function place(r: DOMRect, side: TooltipSide, height: number): CSSProperties {
  const inside = window.innerHeight - height - GAP;
  if (side === "end" && r.right + GAP + MAX_WIDTH + GAP <= window.innerWidth) {
    const left = r.right + GAP;
    if (r.top + ROOM_BELOW <= window.innerHeight && r.top <= inside) return { left, top: r.top };
    // Près du bas de la fenêtre : alignée sur le bas de l'élément, vers le haut.
    return r.bottom - height >= GAP ? { left, bottom: window.innerHeight - r.bottom } : { left, top: Math.max(GAP, inside) };
  }
  const left = Math.max(GAP, Math.min(r.left, window.innerWidth - MAX_WIDTH - GAP));
  if (r.bottom + ROOM_BELOW <= window.innerHeight && r.bottom + GAP <= inside) return { left, top: r.bottom + GAP };
  return r.top - GAP - height >= GAP ? { left, bottom: window.innerHeight - r.top + GAP } : { left, top: Math.max(GAP, inside) };
}

export function Tooltip({
  content,
  shortcut,
  hover = true,
  side = "below",
  beside,
  children,
}: {
  content: string;
  shortcut?: string;
  /** Côté de l'infobulle (`below` par défaut). */
  side?: TooltipSide;
  /** Sélecteur de l'ancêtre dont la boîte place l'infobulle (la ligne d'une case) ; par défaut, l'élément. */
  beside?: string;
  /** Ouverte aussi au survol (faux pour une région qui contient d'autres éléments à infobulle). */
  hover?: boolean;
  children: ReactElement;
}): JSX.Element {
  const t = useT();
  const id = useId();
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const child = children as ReactElement<ChildProps>;
  const p = child.props;
  const open = (e: { currentTarget: HTMLElement }): void => {
    setAnchor(((beside === undefined ? null : e.currentTarget.closest(beside)) ?? e.currentTarget).getBoundingClientRect());
    window.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail: id }));
  };
  // Sa hauteur dépend du texte et des polices : mesurée une fois rendue, avant l'affichage.
  const box = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => {
    if (anchor !== null && box.current !== null) setHeight(box.current.offsetHeight);
  }, [anchor, content, shortcut]);
  // Une seule infobulle à la fois : celle qui s'ouvre ferme les autres (survol et focus mêlés).
  const isOpen = anchor !== null;
  useEffect(() => {
    if (!isOpen) return;
    const onOther = (e: Event): void => {
      if ((e as CustomEvent<string>).detail !== id) setAnchor(null);
    };
    window.addEventListener(OPEN_EVENT, onOther);
    return () => window.removeEventListener(OPEN_EVENT, onOther);
  }, [isOpen, id]);
  const close = (): void => setAnchor(null);
  // Focus reçu sans appui du pointeur (clavier) ; appui en cours sur l'élément.
  const [keyFocus, setKeyFocus] = useState(false);
  const described = [p["aria-describedby"], anchor === null ? undefined : id]
    .filter((x) => x !== undefined)
    .join(" ");
  const trigger = cloneElement(child, {
    "data-tip": content,
    ...(described === "" ? {} : { "aria-describedby": described }),
    onMouseEnter: (e) => {
      p.onMouseEnter?.(e);
      if (hover) open(e);
    },
    onMouseLeave: (e) => {
      p.onMouseLeave?.(e);
      // Élément focalisé sans pointeur (clavier) : son infobulle de focus reste ouverte après le survol.
      if (hover && !(keyFocus && e.currentTarget === document.activeElement)) close();
    },
    // Phase de capture : laisse `onFocus`/`onBlur` à l'enfant (le séparateur des panneaux les
    // impose), et ne s'ouvre que pour l'élément lui-même, pas pour un descendant focalisé.
    onMouseDownCapture: (e) => {
      p.onMouseDownCapture?.(e);
      markPress(e.currentTarget);
    },
    onFocusCapture: (e) => {
      p.onFocusCapture?.(e);
      if (e.target !== e.currentTarget) return;
      setKeyFocus(!takePress(e.currentTarget));
      if (quiet.target !== e.currentTarget) open(e);
    },
    onBlurCapture: (e) => {
      p.onBlurCapture?.(e);
      if (e.target !== e.currentTarget) return;
      setKeyFocus(false);
      close();
    },
    onKeyDown: (e) => {
      p.onKeyDown?.(e);
      if (e.key === "Escape") close();
    },
  });
  return (
    <>
      {trigger}
      {anchor !== null &&
        createPortal(
          <div role="tooltip" id={id} ref={box} className="tooltip" style={place(anchor, side, height)}>
            <span className="tooltip-text">{content}</span>
            {shortcut !== undefined && (
              <span className="tooltip-keys mono">{shortcutLabel(shortcut, t("key-shift"), t("key-enter"))}</span>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
