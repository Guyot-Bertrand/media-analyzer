// Dossier annoncé d'une copie locale (M8g, COPY.PATH.01) : chaque risque du chemin a son texte.
import type { CopyFolder } from "@contract";
import { screen } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { CopyFolderNote } from "./CopyFolderNote";

const FOLDER: CopyFolder = { path: "/home/demo/a & b $$/demo-host-2026-12-30", name: "demo-host-2026-12-30", resumed: false, risks: ["ampersand", "dollars"] };

describe("folder of a copy", () => {
  test("every risk has its own text, in both languages", () => {
    covers("COPY.PATH.01");
    const texts = (["fr", "en"] as const).flatMap((locale) => {
      const { unmount } = renderWithApp(<CopyFolderNote folder={FOLDER} />, { locale });
      const said = [screen.getByTestId("copy-risk-ampersand"), screen.getByTestId("copy-risk-dollars")].map((e) => e.textContent ?? "");
      expect(said[0]).toMatch(locale === "fr" ? /«\u00a0&\u00a0»/ : /“&”/);
      expect(said[1]).toMatch(locale === "fr" ? /«\u00a0\$\$\u00a0»/ : /“\$\$”/);
      for (const text of said) expect(text).toContain("FFmpeg");
      unmount();
      return said;
    });
    expect(new Set(texts).size).toBe(4);
  });
});
