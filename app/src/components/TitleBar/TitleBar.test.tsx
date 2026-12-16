import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import type { HostInfo } from "../../api/types";
import { renderWithApp } from "../../test/render";
import { TitleBar } from "./TitleBar";

function renderBar(info: HostInfo | null): void {
  renderWithApp(
    <TitleBar
      compact={false}
      hidden={{ structure: false, report: false, data: false }}
      onTogglePanel={() => undefined}
      onOpen={() => undefined}
      onCloseFile={() => undefined}
      onSettings={() => undefined}
      file={null}
      navigation={null}
    />,
    { state: { hostInfo: info } },
  );
}

function fileMenuEntries(): string[] {
  fireEvent.click(screen.getByRole("button", { name: "Fichier" }));
  return screen.getAllByRole("menuitem").map((e) => e.querySelector(".menu-item-label")?.textContent ?? "");
}

describe("quit entry of the file menu", () => {
  test.each(["foreground", "window"] as const)("present in %s mode", (mode) => {
    renderBar({ version: "0.6.0", mode, token: false });
    expect(fileMenuEntries()).toEqual(["Ouvrir…", "Quitter l’application"]);
  });

  test.each(["serve", "dev"] as const)("absent in %s mode", (mode) => {
    renderBar({ version: "0.6.0", mode, token: false });
    expect(fileMenuEntries()).toEqual(["Ouvrir…"]);
  });

  test("absent while the mode is unknown", () => {
    renderBar(null);
    expect(fileMenuEntries()).toEqual(["Ouvrir…"]);
  });
});
