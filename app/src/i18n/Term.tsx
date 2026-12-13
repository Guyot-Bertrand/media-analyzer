// Terme normatif (élément de syntaxe, indicateur TR 101 290, nom de norme) : affiché tel quel,
// jamais traduit ni pseudo-localisé ; seule son infobulle est traduite (I18N.TERMS.01).
// L'infobulle passe par `title` en attendant le composant `Tooltip`.
import type { JSX } from "react";
import { useT } from "./I18nProvider";

export function Term({ name, tipId }: { name: string; tipId: string }): JSX.Element {
  const t = useT();
  return (
    <span className="term" lang="en" translate="no" title={t(tipId)}>
      {name}
    </span>
  );
}
