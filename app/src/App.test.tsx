import { act, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { App } from "./App";
import { syntheticSettings } from "./test/fixtures/syntheticEngine";
import { renderWithApp } from "./test/render";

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
