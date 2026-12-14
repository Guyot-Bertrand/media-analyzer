import type * as React from "react";
import { AppShell } from "./components/AppShell/AppShell";
import { I18nProvider } from "./i18n/I18nProvider";
import { resolveLocale, type RenderLocale } from "./i18n/locale";
import { useApp } from "./store/context";
import { useTheme } from "./theme";

/**
 * Racine de l'interface, sous `AppProvider` ; les vues de l'écran principal s'y ajoutent au fil
 * des tâches de M6a. Langue : réglage `ui.language` du moteur résolu contre les langues du
 * navigateur, ou pseudo-langue si `pseudo` (développement et construction `mock` seulement, voir
 * `main.tsx`). Thème posé sur <html> (`useTheme`). L'état de la liaison avec le moteur (`data-testid="connection"`)
 * est dit par la barre d'état.
 */
export function App({ pseudo = false }: { pseudo?: boolean }): React.JSX.Element {
  const language = useApp((s) => s.settings?.ui.language ?? "system");
  const locale: RenderLocale = pseudo ? "pseudo" : resolveLocale(language, navigator.languages);
  useTheme();
  return (
    <I18nProvider locale={locale}>
      <div className="app-root" data-testid="app-root">
        <AppShell />
      </div>
    </I18nProvider>
  );
}
