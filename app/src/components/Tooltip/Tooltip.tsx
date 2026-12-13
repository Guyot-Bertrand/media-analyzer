// Infobulle (Systeme.dc.html) : texte explicatif et raccourci rappelé, ouverte au survol et au
// focus de l'élément, fermée par Échap. Le texte est aussi porté par l'élément (`data-tip`), et
// l'infobulle ouverte le décrit (`aria-describedby`).
import {
  cloneElement,
  useId,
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

/** Écart entre l'élément et l'infobulle, et marge au bord de la fenêtre (px). */
const GAP = 6;
/** Largeur maximale de l'infobulle (Systeme.dc.html), pour la garder dans la fenêtre. */
const MAX_WIDTH = 300;
/** Hauteur réservée sous l'élément ; en deçà, l'infobulle s'ouvre au-dessus. */
const ROOM_BELOW = 72;

interface ChildProps {
  "data-tip"?: string;
  "aria-describedby"?: string;
  onMouseEnter?: (e: MouseEvent<HTMLElement>) => void;
  onMouseLeave?: (e: MouseEvent<HTMLElement>) => void;
  onFocusCapture?: (e: FocusEvent<HTMLElement>) => void;
  onBlurCapture?: (e: FocusEvent<HTMLElement>) => void;
  onKeyDown?: (e: KeyboardEvent<HTMLElement>) => void;
}

/** Position fixe de l'infobulle d'après la boîte de l'élément. */
function place(r: DOMRect): CSSProperties {
  const left = Math.max(GAP, Math.min(r.left, window.innerWidth - MAX_WIDTH - GAP));
  return r.bottom + ROOM_BELOW > window.innerHeight
    ? { left, bottom: window.innerHeight - r.top + GAP }
    : { left, top: r.bottom + GAP };
}

export function Tooltip({
  content,
  shortcut,
  hover = true,
  children,
}: {
  content: string;
  shortcut?: string;
  /** Ouverte aussi au survol (faux pour une région qui contient d'autres éléments à infobulle). */
  hover?: boolean;
  children: ReactElement;
}): JSX.Element {
  const t = useT();
  const id = useId();
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const child = children as ReactElement<ChildProps>;
  const p = child.props;
  const open = (e: { currentTarget: HTMLElement }): void =>
    setAnchor(e.currentTarget.getBoundingClientRect());
  const close = (): void => setAnchor(null);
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
      if (hover) close();
    },
    // Phase de capture : laisse `onFocus`/`onBlur` à l'enfant (le séparateur des panneaux les
    // impose), et ne s'ouvre que pour l'élément lui-même, pas pour un descendant focalisé.
    onFocusCapture: (e) => {
      p.onFocusCapture?.(e);
      if (e.target === e.currentTarget) open(e);
    },
    onBlurCapture: (e) => {
      p.onBlurCapture?.(e);
      if (e.target === e.currentTarget) close();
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
          <div role="tooltip" id={id} className="tooltip" style={place(anchor)}>
            <span className="tooltip-text">{content}</span>
            {shortcut !== undefined && (
              <span className="tooltip-keys mono">{shortcutLabel(shortcut, t("key-shift"))}</span>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
