import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import type { HostInfo } from "../../api/types";
import { fakeHost, renderWithApp } from "../../test/render";
import { RETIRE_SERVICE_COMMAND, UpdateBanner } from "./UpdateBanner";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function setup(hostInfo: HostInfo | null, locale: "fr" | "en" = "fr") {
  const quits: number[] = [];
  const host = {
    ...fakeHost,
    quit: () => {
      quits.push(1);
      return Promise.resolve();
    },
  };
  const r = renderWithApp(<UpdateBanner />, { host, locale, state: { hostInfo } });
  return { ...r, quits };
}

describe("update banner", () => {
  test("the build version is injected from package.json", () => {
    expect(__APP_VERSION__).toMatch(/^\d+\.\d+\.\d+/);
  });

  test("nothing is shown when the versions match, in dev mode or before host info", () => {
    setup({ version: __APP_VERSION__, mode: "foreground", token: false });
    expect(screen.queryByTestId("update-banner")).toBeNull();
    setup({ version: "0.0.1", mode: "dev", token: false });
    expect(screen.queryByTestId("update-banner")).toBeNull();
    setup({ version: "0.0.1", mode: "window", token: false });
    expect(screen.queryByTestId("update-banner")).toBeNull();
    setup(null);
    expect(screen.queryByTestId("update-banner")).toBeNull();
  });

  test("in the foreground, an older instance offers to quit", async () => {
    const { quits, store } = setup({ version: "0.5.9", mode: "foreground", token: false });
    const banner = screen.getByTestId("update-banner");
    expect(plain(banner.textContent)).toContain(
      "L’application a été mise à jour : redémarrez-la pour utiliser la nouvelle version.",
    );
    expect(screen.queryByTestId("update-serve-hint")).toBeNull();
    fireEvent.click(screen.getByTestId("update-quit"));
    await waitFor(() => expect(store.getState().stopped).toBe(true));
    expect(quits).toEqual([1]);
  });

  test("an old service bridge is told to retire the service, never to restart it", () => {
    const { quits } = setup({ version: "0.0.1", mode: "serve", token: false }, "en");
    const banner = screen.getByTestId("update-banner");
    expect(banner.textContent).toContain("The application has been updated: restart it to use the new version.");
    const hint = screen.getByTestId("update-serve-hint").textContent ?? "";
    expect(RETIRE_SERVICE_COMMAND).toBe("systemctl --user disable --now media-analyzer");
    expect(hint).toContain(RETIRE_SERVICE_COMMAND);
    expect(hint).toContain("The old service has been removed");
    expect(hint).toContain("then start media-analyzer again");
    expect(hint).not.toContain("restart media-analyzer");
    expect(screen.queryByTestId("update-quit")).toBeNull();
    expect(quits).toEqual([]);
  });

  test("the retire hint is translated in French", () => {
    setup({ version: "0.0.1", mode: "serve", token: false });
    const hint = plain(screen.getByTestId("update-serve-hint").textContent);
    expect(hint).toContain("L’ancien service est retiré");
    expect(hint).toContain("systemctl --user disable --now media-analyzer");
    expect(hint).toContain("puis relancez media-analyzer");
  });

  test("the banner stays until the versions match", () => {
    const { store } = setup({ version: "0.5.9", mode: "serve", token: false });
    expect(screen.getByTestId("update-banner")).toBeInTheDocument();
    act(() => store.setState({ hostInfo: { version: __APP_VERSION__, mode: "serve", token: false } }));
    expect(screen.queryByTestId("update-banner")).toBeNull();
  });
});
