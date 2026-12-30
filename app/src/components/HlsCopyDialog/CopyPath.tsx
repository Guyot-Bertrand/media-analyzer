// Chemin du dossier d'une copie locale (M8g, COPY.PATH.01), sur une ligne : coupé en son milieu s'il
// dépasse (le nom du dossier reste lu), entier dans l'infobulle. Le texte de l'élément est toujours le
// chemin entier : sélectionné et copié, il l'est en entier.
import type { JSX } from "react";
import { Tooltip } from "../Tooltip/Tooltip";
import "./CopyPath.css";

export function CopyPath({ path }: { path: string }): JSX.Element {
  const cut = Math.max(path.lastIndexOf("/"), 0);
  const name = path.slice(cut);
  return (
    <Tooltip content={path}>
      <span className="copy-path mono" translate="no" data-testid="copy-path">
        <span className="copy-path-head" style={{ maxWidth: `calc(100% - ${name.length}ch)` }}>
          {path.slice(0, cut)}
        </span>
        <span>{name}</span>
      </span>
    </Tooltip>
  );
}
