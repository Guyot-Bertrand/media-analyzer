// Rendu de test d'une vue dans l'application : transport factice, client, store (préférences en
// mémoire, état de départ imposé), hôte factice et traduction.
import { render, type RenderResult } from "@testing-library/react";
import { useEffect, type ReactElement, type ReactNode } from "react";
import { EngineClient } from "../api/client";
import type { Host } from "../api/types";
import { I18nProvider } from "../i18n/I18nProvider";
import type { RenderLocale } from "../i18n/locale";
import { createAppStore, type AppState, type AppStore } from "../store/app";
import { AppProvider } from "../store/context";
import { DEFAULT_PREFS, type UiPrefs, memoryPrefs } from "../store/prefs";
import { FakeTransport } from "./fakeTransport";

/** Hôte factice : aucun fichier, aucune complétion ; mode `dev` (« Quitter » absent). */
export const fakeHost: Host = {
  kind: "mock",
  canDropFiles: false,
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
  list: () => Promise.resolve({ ok: false, reason: "missing" }),
  home: () => Promise.resolve(null),
  info: () => Promise.resolve({ version: "test", mode: "dev", token: false }),
  quit: () => Promise.resolve(),
};

/** Retire les abonnements du store au démontage du rendu. */
function StoreLifetime({ store, children }: { store: AppStore; children: ReactNode }): ReactNode {
  useEffect(() => () => store.dispose(), [store]);
  return children;
}

export function renderWithApp(
  ui: ReactElement,
  o: {
    transport?: FakeTransport;
    prefs?: Partial<UiPrefs>;
    locale?: RenderLocale;
    state?: Partial<AppState>;
    host?: Host;
  } = {},
): RenderResult & { store: AppStore; transport: FakeTransport } {
  const transport = o.transport ?? new FakeTransport();
  const client = new EngineClient(transport);
  const store = createAppStore(client, memoryPrefs({ ...DEFAULT_PREFS, ...o.prefs }));
  if (o.state !== undefined) store.setState(o.state);
  const locale = o.locale ?? "fr";
  const wrap = (child: ReactElement): ReactElement => (
    <I18nProvider locale={locale}>
      <AppProvider client={client} host={o.host ?? fakeHost} store={store}>
        <StoreLifetime store={store}>{child}</StoreLifetime>
      </AppProvider>
    </I18nProvider>
  );
  const result = render(wrap(ui));
  return {
    ...result,
    // Un nouveau rendu garde le même client, le même store et la même langue.
    rerender: (next) => result.rerender(wrap(<>{next}</>)),
    store,
    transport,
  };
}
