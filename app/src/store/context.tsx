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
 * Lit le lancement auprès de l'hôte (`Host.info`) : à l'ouverture, à chaque connexion rétablie si la
 * lecture précédente a échoué (choix du transport en échec au démarrage), et de nouveau à chaque
 * connexion rétablie après une perte : le pont a pu être relancé dans une autre version (bandeau de
 * mise à jour) ou un autre mode. Une lecture en vol pendant une perte et un retour ne vaut pas pour
 * l'hôte revenu : réglée (réponse ou échec), elle est refaite aussitôt si la connexion est là ; un
 * échec sans perte attend le prochain retour (jamais de boucle). Un hôte injoignable n'est pas une
 * erreur à journaliser : la barre d'état le dit.
 */
export function useHostInfoLoader(): void {
  const { host, store } = useAppContext();
  const known = useStore(store, (s) => s.hostInfo !== null);
  const connection = useStore(store, (s) => s.connection);
  const asking = useRef(false);
  /** Connexion perdue depuis la dernière lecture : relire à son retour. */
  const stale = useRef(false);
  /** Pertes de connexion vues (une lecture compare le compte de son départ à celui de sa fin). */
  const losses = useRef(0);
  /** Composant monté : une lecture réglée après le démontage ne relance rien. */
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  useEffect(() => {
    const lostNow = (c: AppState["connection"]): boolean => c === "down" || c === "taken-over" || c === "token";
    const read = (): void => {
      stale.current = false;
      asking.current = true;
      const from = losses.current;
      /** Fin d'une lecture : refaite si une perte l'a traversée et que la connexion est revenue. */
      const done = (): void => {
        asking.current = false;
        if (!alive.current) return;
        if (losses.current !== from) {
          stale.current = true;
          if (store.getState().connection === "up") read();
        }
      };
      host.info().then(
        (hostInfo) => {
          store.setState({ hostInfo });
          done();
        },
        (e: unknown) => {
          if (!(e instanceof TransportFailure && (e.kind === "disconnected" || e.kind === "token"))) console.error("host info failed", e);
          // Déjà connu : l'information gardée est peut-être périmée, relue au prochain retour.
          if (store.getState().hostInfo !== null) stale.current = true;
          done();
        },
      );
    };
    const lost = lostNow(connection);
    if (lost) losses.current += 1;
    if (known && lost) stale.current = true;
    const reread = known && stale.current && connection === "up";
    if ((known && !reread) || asking.current || lost) return;
    read();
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
