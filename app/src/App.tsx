import type * as React from "react";
import { I18nProvider } from "./i18n/I18nProvider";
import { resolveLocale, type RenderLocale } from "./i18n/locale";
import { useApp } from "./store/context";

/**
 * Racine de l'interface, sous `AppProvider` ; les vues de l'écran principal s'y ajoutent au fil
 * des tâches de M6a. Langue : réglage `ui.language` du moteur résolu contre les langues du
 * navigateur, ou pseudo-langue si `pseudo` (développement et construction `mock` seulement, voir
 * `main.tsx`). Témoin `connection` (`data-state` : `connecting`, `up` ou `down`) tiré du store ;
 * la barre d'état (Tâche 20) le remplace.
 */
export function App({ pseudo = false }: { pseudo?: boolean }): React.JSX.Element {
  const language = useApp((s) => s.settings?.ui.language ?? "system");
  const connection = useApp((s) => s.connection);
  const locale: RenderLocale = pseudo ? "pseudo" : resolveLocale(language, navigator.languages);
  return (
    <I18nProvider locale={locale}>
      <div className="app-root" data-testid="app-root">
        <span data-testid="connection" data-state={connection} hidden />
      </div>
    </I18nProvider>
  );
}
