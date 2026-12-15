// Contexte de l'application : store, client du moteur et hôte, fournis à l'arbre des vues.
import { createContext, useCallback, useContext, useEffect, useMemo, useRef } from "react";
import type { JSX, ReactNode } from "react";
import { useStore, type StoreApi } from "zustand";
import type { EngineClient } from "../api/client";
import { TransportFailure, asFailure } from "../api/errors";
import type { Host } from "../api/types";
import type { AppState } from "./app";

interface AppContextValue {
  client: EngineClient;
  host: Host;
  store: StoreApi<AppState>;
}

const AppContext = createContext<AppContextValue | null>(null);

export function AppProvider({
  client,
  host,
  store,
  children,
}: {
  client: EngineClient;
  host: Host;
  store: StoreApi<AppState>;
  children: ReactNode;
}): JSX.Element {
  const value = useMemo(() => ({ client, host, store }), [client, host, store]);
  return <AppContext.Provider value={value}>{children}</AppContext.Provider>;
}

function useAppContext(): AppContextValue {
  const ctx = useContext(AppContext);
  if (ctx === null) throw new Error("useApp/useClient/useHost hors d'un AppProvider");
  return ctx;
}

/** Tranche du store ; le composant se rend de nouveau quand elle change (`Object.is`). */
export function useApp<T>(sel: (s: AppState) => T): T {
  return useStore(useAppContext().store, sel);
}

/** Store lui-même (actions hors rendu, tests). */
export function useAppStore(): StoreApi<AppState> {
  return useAppContext().store;
}

export function useClient(): EngineClient {
  return useAppContext().client;
}

export function useHost(): Host {
  return useAppContext().host;
}

/**
 * Lit le lancement auprès de l'hôte (`Host.info`) tant qu'il n'est pas connu : à l'ouverture, puis
 * à chaque connexion rétablie si la lecture précédente a échoué (choix du transport en échec au
 * démarrage). Un hôte injoignable n'est pas une erreur à journaliser : la barre d'état le dit.
 */
export function useHostInfoLoader(): void {
  const { host, store } = useAppContext();
  const known = useStore(store, (s) => s.hostInfo !== null);
  const connection = useStore(store, (s) => s.connection);
  const asking = useRef(false);
  useEffect(() => {
    if (known || asking.current || connection === "down" || connection === "taken-over" || connection === "token") return;
    asking.current = true;
    host.info().then(
      (hostInfo) => {
        asking.current = false;
        store.setState({ hostInfo });
      },
      (e: unknown) => {
        asking.current = false;
        if (!(e instanceof TransportFailure && (e.kind === "disconnected" || e.kind === "token"))) console.error("host info failed", e);
      },
    );
  }, [host, store, known, connection]);
}

/**
 * « Quitter l'application » : demande l'arrêt à l'hôte ; s'il l'accepte, l'interface passe à
 * l'écran « Application arrêtée » (`stopped`) et ferme le client (transport compris) : ni erreur
 * de connexion, ni reconnexion. S'il échoue, l'échec est montré (`quitError`, dialogue d'erreur)
 * et l'application continue.
 */
export function useQuit(): () => void {
  const { client, host, store } = useAppContext();
  return useCallback(() => {
    host.quit().then(
      () => {
        store.setState({ stopped: true });
        client.dispose();
      },
      (e: unknown) => store.setState({ quitError: asFailure(e) }),
    );
  }, [client, host, store]);
}
