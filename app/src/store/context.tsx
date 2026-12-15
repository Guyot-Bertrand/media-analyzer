// Contexte de l'application : store, client du moteur et hôte, fournis à l'arbre des vues.
import { createContext, useContext, useMemo } from "react";
import type { JSX, ReactNode } from "react";
import { useStore, type StoreApi } from "zustand";
import type { EngineClient } from "../api/client";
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
