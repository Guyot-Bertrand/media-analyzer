import { act, fireEvent, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { syntheticSettings } from "./test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "./test/render";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("./video/gl", () => import("./test/fakeGl"));

test("app renders its root", () => {
  renderWithApp(<App />);
  expect(screen.getByTestId("app-root")).toBeInTheDocument();
});

test("connection witness follows the store", () => {
  const { store } = renderWithApp(<App />);
  const witness = screen.getByTestId("connection");
  expect(witness).toHaveAttribute("data-state", "connecting");
  act(() => store.setState({ connection: "up" }));
  expect(witness).toHaveAttribute("data-state", "up");
  act(() => store.setState({ connection: "down" }));
  expect(witness).toHaveAttribute("data-state", "down");
});

test("app language follows the engine setting, pseudo-locale when asked", () => {
  const settings = syntheticSettings();
  const { store, rerender } = renderWithApp(<App />, { state: { settings } });
  expect(document.documentElement.lang).toBe("fr");
  act(() => store.setState({ settings: { ...settings, ui: { ...settings.ui, language: "en" } } }));
  expect(document.documentElement.lang).toBe("en");
  rerender(<App pseudo />);
  // La pseudo-langue se rend sur une base française.
  expect(document.documentElement.lang).toBe("fr");
});

test("quit from the file menu shows the stopped screen and never reconnects", async () => {
  const quits: number[] = [];
  const host = {
    ...fakeHost,
    info: () => Promise.resolve({ version: "0.6.0", mode: "foreground" as const, token: false }),
    quit: () => {
      quits.push(1);
      return Promise.resolve();
    },
  };
  const { transport } = renderWithApp(<App />, { host });
  // Mode lu à l'ouverture : l'entrée « Quitter » apparaît au premier plan (langue du navigateur :
  // anglais sous jsdom).
  await act(async () => {
    await Promise.resolve();
  });
  fireEvent.click(screen.getByRole("button", { name: "File" }));
  fireEvent.click(screen.getByRole("menuitem", { name: /Quit the application/ }));
  expect(await screen.findByRole("heading", { name: "Application stopped" })).toBeInTheDocument();
  expect(screen.getByText("You can close this tab.")).toBeInTheDocument();
  expect(quits).toHaveLength(1);
  // Ni erreur de connexion, ni reconnexion : le transport est fermé, la perte n'est pas dite.
  expect(transport.disposed).toBe(true);
  act(() => transport.connect(false));
  expect(screen.queryByTestId("connection")).toBeNull();
  expect(screen.queryByTestId("welcome")).toBeNull();
  expect(transport.reconnects).toBe(0);
});

test("a failed quit is shown to the user and the app keeps running", async () => {
  const host = {
    ...fakeHost,
    info: () => Promise.resolve({ version: "0.6.0", mode: "foreground" as const, token: false }),
    quit: () => Promise.reject(new TransportFailure("disconnected", "pont injoignable")),
  };
  const { transport } = renderWithApp(<App />, { host });
  await act(async () => {
    await Promise.resolve();
  });
  fireEvent.click(screen.getByRole("button", { name: "File" }));
  fireEvent.click(screen.getByRole("menuitem", { name: /Quit the application/ }));
  const dialog = await screen.findByRole("alertdialog");
  expect(dialog).toHaveTextContent("The engine no longer responds");
  expect(screen.queryByTestId("stopped")).toBeNull();
  expect(transport.disposed).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(screen.getByTestId("welcome")).toBeInTheDocument();
});
