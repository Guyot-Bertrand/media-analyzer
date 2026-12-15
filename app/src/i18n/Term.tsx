// Terme normatif (élément de syntaxe, indicateur TR 101 290, nom de norme) : affiché tel quel,
// jamais traduit ni pseudo-localisé ; seule son infobulle (composant commun `Tooltip`) est
// traduite (I18N.TERMS.01).
import type { JSX } from "react";
import { Tooltip } from "../components/Tooltip/Tooltip";
import { useT } from "./I18nProvider";

export function Term({ name, tipId }: { name: string; tipId: string }): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t(tipId)}>
      <span className="term" lang="en" translate="no">
        {name}
      </span>
    </Tooltip>
  );
}
