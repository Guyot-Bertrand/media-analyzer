import { useState } from "react";
import type * as React from "react";
import { AppShell } from "./components/AppShell/AppShell";
import { OpenFlowProvider, useOpenFlow } from "./components/OpenDialog/openFlow";
import { SettingsFlowProvider } from "./components/SettingsDialog/settingsFlow";
import { ErrorDialog } from "./components/ErrorDialog/ErrorDialog";
import { StoppedScreen } from "./components/StoppedScreen/StoppedScreen";
import { UpdateBanner } from "./components/UpdateBanner/UpdateBanner";
import { WelcomeScreen } from "./components/WelcomeScreen/WelcomeScreen";
import { I18nProvider } from "./i18n/I18nProvider";
import { resolveLocale, windowSystemLanguages, type RenderLocale } from "./i18n/locale";
import { EngineFailure } from "./api/errors";
import { failedVariant, manifestKept } from "./store/app";
import { useApp, useAppStore, useHostInfoLoader } from "./store/context";
import { useTheme } from "./theme";

/**
 * Écran principal avec un fichier prêt, accueil sinon. Un autre fichier ouvert depuis l'écran
 * principal le garde jusqu'à l'issue de l'ouverture (l'état des vues, filtres du rapport compris,
 * n'est pas perdu) ; un échec ou un format à choisir ramène à l'accueil. L'échec d'une variante du
 * manifeste ouvert, lui, garde l'écran principal sous son dialogue.
 */
function Screens(): React.JSX.Element {
  const flow = useOpenFlow();
  const state = useApp((s) => s.session?.state ?? "idle");
  const [wasMain, setWasMain] = useState(false);
  // Analyse d'une variante en attente de sa reconstitution, ou en échec : l'arbre du manifeste reste là.
  const kept = useApp(manifestKept);
  const main = state === "ready" || (wasMain && (flow.opening !== null || kept));
  if (main !== wasMain) setWasMain(main);
  return (
    <>
      {main ? <AppShell /> : <WelcomeScreen />}
      <VariantFailure />
    </>
  );
}

/**
 * Échec de la session d'une variante demandée : dit dans un dialogue d'erreur ; « Fermer » revient à
 * ce qui était analysé avant (le manifeste seul sinon), sur le même état de manifeste.
 */
function VariantFailure(): React.JSX.Element | null {
  const store = useAppStore();
  const flow = useOpenFlow();
  const request = useApp(failedVariant);
  const error = useApp((s) => s.session?.error ?? null);
  if (request === null || error === null || flow.diagnosing) return null;
  const back = (): void => {
    store
      .getState()
      .leaveFailedVariant()
      .catch((e: unknown) => console.error("leaving the failed variant failed", e));
  };
  return <ErrorDialog error={new EngineFailure(error)} onClose={back} onDiagnostic={flow.exportDiagnostic} />;
}

/**
 * Racine de l'interface, sous `AppProvider` : écran principal avec un fichier ouvert (session
 * prête), accueil sinon ; l'ouverture et ses dialogues sont communs aux deux (`OpenFlowProvider`).
 * Langue : réglage `ui.language` du moteur résolu contre les langues du navigateur, ou pseudo-langue
 * si `pseudo` (développement et construction `mock` seulement, voir `main.tsx`). Thème posé sur
 * <html> (`useTheme`). L'état de la liaison avec le moteur (`data-testid="connection"`) est dit par
 * la barre d'état ; celui de la session par le témoin `data-testid="session"` (`data-state`,
 * `data-session`). Le lancement (`Host.info` : mode, pour « Quitter ») est lu au démarrage ; après
 * « Quitter l'application », l'écran « Application arrêtée » remplace tout ; son échec est dit par
 * le dialogue d'erreur. Une version du pont différente de celle de l'interface (instance ancienne
 * après une mise à jour) est dite par le bandeau de mise à jour, au-dessus de l'écran.
 */
export function App({ pseudo = false }: { pseudo?: boolean }): React.JSX.Element {
  const state = useApp((s) => s.session?.state ?? "idle");
  const sessionId = useApp((s) => s.sessionId);
  const stopped = useApp((s) => s.stopped);
  const quitError = useApp((s) => s.quitError);
  const store = useAppStore();
  useTheme();
  useHostInfoLoader();
  if (stopped) {
    return (
      <AppLocale pseudo={pseudo}>
        <div className="app-root" data-testid="app-root">
          <StoppedScreen />
        </div>
      </AppLocale>
    );
  }
  return (
    <AppLocale pseudo={pseudo}>
      <OpenFlowProvider>
        <SettingsFlowProvider>
          <div className="app-root" data-testid="app-root">
            <UpdateBanner />
            <Screens />
            {quitError !== null && (
              <ErrorDialog error={quitError} onClose={() => store.setState({ quitError: null })} />
            )}
            <span data-testid="session" data-state={state} data-session={sessionId ?? ""} hidden />
          </div>
        </SettingsFlowProvider>
      </OpenFlowProvider>
    </AppLocale>
  );
}

/**
 * Langue de l'interface : réglage `ui.language` du moteur résolu contre la langue du système (dans
 * la fenêtre, la locale de l'environnement posée par la fenêtre ; sinon les langues du
 * navigateur), ou pseudo-langue si `pseudo` ; changée à chaud, sans relire les données
 * (I18N.SWITCH.01).
 */
export function AppLocale({ pseudo = false, children }: { pseudo?: boolean; children: React.ReactNode }): React.JSX.Element {
  const language = useApp((s) => s.settings?.ui.language ?? "system");
  const locale: RenderLocale = pseudo ? "pseudo" : resolveLocale(language, windowSystemLanguages(window) ?? navigator.languages);
  return <I18nProvider locale={locale}>{children}</I18nProvider>;
}
