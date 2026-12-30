// Chemin du dossier d'une copie locale (M8g, COPY.PATH.01), sur une ligne : coupé en son milieu s'il
// dépasse, puis dans le nom du dossier, dont la fin (la date, « -2 ») reste toujours lue. Entier dans
// l'infobulle, que le clavier ouvre aussi quand le chemin est coupé. Le texte de l'élément est toujours le
// chemin entier : sélectionné et copié, il l'est en entier.
import { useLayoutEffect, useRef, useState, type JSX } from "react";
import { Tooltip } from "../Tooltip/Tooltip";
import "./CopyPath.css";

/** Fin du nom du dossier qui ne se coupe pas : « -2026-12-30-12 ». */
const TAIL = 14;
/** Largeur gardée au début du chemin (« … »), en caractères. */
const HEAD = 2;

export function CopyPath({ path }: { path: string }): JSX.Element {
  const cut = Math.max(path.lastIndexOf("/"), 0);
  const name = path.slice(cut);
  const tail = name.slice(-TAIL);
  const root = useRef<HTMLSpanElement>(null);
  const [clipped, setClipped] = useState(false);
  useLayoutEffect(() => {
    const el = root.current;
    if (el === null) return;
    const measure = (): void => setClipped([...el.querySelectorAll(".copy-path-cut")].some((e) => e.scrollWidth > e.clientWidth));
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [path]);
  return (
    <Tooltip content={path}>
      <span ref={root} className="copy-path mono" translate="no" data-testid="copy-path" {...(clipped ? { tabIndex: 0 } : {})}>
        <span className="copy-path-cut" style={{ maxWidth: `max(${HEAD}ch, calc(100% - ${name.length}ch))` }}>
          {path.slice(0, cut)}
        </span>
        <span>
          <span className="copy-path-cut" style={{ maxWidth: `calc(100% - ${tail.length + HEAD}ch)` }}>
            {name.slice(0, -TAIL)}
          </span>
          <span>{tail}</span>
        </span>
      </span>
    </Tooltip>
  );
}
