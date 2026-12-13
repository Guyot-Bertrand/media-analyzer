// Rendu de test d'une vue dans l'application : transport factice, client, store (préférences en
// mémoire, état de départ imposé), hôte factice et traduction.
import { render, type RenderResult } from "@testing-library/react";
import type { ReactElement } from "react";
import type { StoreApi } from "zustand";
import { EngineClient } from "../api/client";
import type { Host } from "../api/types";
import { I18nProvider } from "../i18n/I18nProvider";
import type { RenderLocale } from "../i18n/locale";
import { createAppStore, type AppState } from "../store/app";
import { AppProvider } from "../store/context";
import { DEFAULT_PREFS, type UiPrefs, memoryPrefs } from "../store/prefs";
import { FakeTransport } from "./fakeTransport";

/** Hôte factice : aucun fichier, aucune complétion. */
export const fakeHost: Host = {
  kind: "mock",
  canDropFiles: false,
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
};

export function renderWithApp(
  ui: ReactElement,
  o: {
    transport?: FakeTransport;
    prefs?: Partial<UiPrefs>;
    locale?: RenderLocale;
    state?: Partial<AppState>;
  } = {},
): RenderResult & { store: StoreApi<AppState>; transport: FakeTransport } {
  const transport = o.transport ?? new FakeTransport();
  const client = new EngineClient(transport);
  const store = createAppStore(client, memoryPrefs({ ...DEFAULT_PREFS, ...o.prefs }));
  if (o.state !== undefined) store.setState(o.state);
  const locale = o.locale ?? "fr";
  const wrap = (child: ReactElement): ReactElement => (
    <I18nProvider locale={locale}>
      <AppProvider client={client} host={fakeHost} store={store}>
        {child}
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
