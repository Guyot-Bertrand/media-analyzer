import { afterEach, describe, expect, test } from "vitest";
import { covers } from "./test/covers";
import { contrast, over, themeTokens } from "./test/contrast";
import { applyTheme, resolveTheme } from "./theme";

/** Requête média factice (`matches` imposé). */
function media(matches: boolean): MediaQueryList {
  return { matches } as MediaQueryList;
}

afterEach(() => {
  delete document.documentElement.dataset["theme"];
});

describe("theme", () => {
  test("theme text and background pairs reach 4.5 to 1", () => {
    covers("UI.THEME.01");
    const tokens = themeTokens();
    // Fonds des panneaux, barres, champs ; text-disabled exclu (WCAG 1.4.3 : composant inactif).
    // Sur une ligne sélectionnée, seuls text et text-2 sont employés (text-3 sombre : 4,49).
    const pairs: [string, string][] = [];
    for (const fg of ["text", "text-2", "text-3"]) {
      for (const bg of ["bg-0", "bg-1", "bg-2", "bg-3", "bg-field"]) pairs.push([fg, bg]);
    }
    pairs.push(["text", "bg-selected"], ["text-2", "bg-selected"]);
    const faults: string[] = [];
    for (const theme of ["dark", "light"] as const) {
      const t = tokens[theme];
      for (const [fg, bg] of pairs) {
        const a = t[fg];
        const b = t[bg];
        if (a === undefined || b === undefined) {
          faults.push(`${theme} ${fg}/${bg} : jeton absent`);
          continue;
        }
        const ratio = contrast(a, b);
        if (ratio < 4.5) faults.push(`${theme} ${fg}/${bg} : ${ratio.toFixed(2)}`);
      }
    }
    expect(faults).toEqual([]);
  });

  test("reconstructed text reaches 4.5 to 1 on its hatching, in both themes", () => {
    covers("UI.THEME.01", "HLS.RECON.07", "UI.MANIFEST.01");
    // Ligne reconstituée (Manifeste, Segments) : texte `origin-reconstructed-text` sur le fond, uni
    // ou sous un trait de hachure (`origin-reconstructed-hatch` posé sur le fond), sur chaque fond
    // de liste, ligne sélectionnée comprise.
    const faults: string[] = [];
    for (const theme of ["dark", "light"] as const) {
      const t = themeTokens()[theme];
      const fg = t["origin-reconstructed-text"];
      const hatch = t["origin-reconstructed-hatch"];
      if (fg === undefined || hatch === undefined) {
        faults.push(`${theme} : jeton absent`);
        continue;
      }
      for (const bgName of ["bg-1", "bg-2", "bg-3", "bg-selected"]) {
        const bg = t[bgName] ?? "";
        for (const [what, back] of [
          ["uni", bg],
          ["hachures", over(hatch, bg)],
        ] as const) {
          const ratio = contrast(fg, back);
          if (ratio < 4.5) faults.push(`${theme} ${bgName} ${what} : ${ratio.toFixed(2)}`);
        }
      }
    }
    expect(faults).toEqual([]);
    expect(over("rgba(255, 255, 255, 0.5)", "#000000")).toBe("#808080");
  });

  test("contrast follows the wcag formula", () => {
    const t = themeTokens().dark;
    const [fg, bg] = [t["text"] ?? "", t["bg-0"] ?? ""];
    expect(contrast(fg, fg)).toBeCloseTo(1, 5);
    // Symétrique, et borné par le noir sur blanc (21:1) : vidéo noire du thème sombre sur fond clair.
    expect(contrast(fg, bg)).toBeCloseTo(contrast(bg, fg), 10);
    const black = t["video-bg"] ?? "";
    const white = themeTokens().light["bg-1"] ?? "";
    expect(contrast(black, white)).toBeCloseTo(21, 5);
    expect(() => contrast("var(--text)", bg)).toThrow("couleur non hexadécimale");
  });

  test("theme is dark by default and follows the system when asked", () => {
    expect(resolveTheme(null, false, null)).toBe("dark");
    expect(resolveTheme("light", false, media(true))).toBe("light");
    expect(resolveTheme("light", true, media(true))).toBe("dark");
    expect(resolveTheme("dark", true, media(false))).toBe("light");
    // Sans requête média (environnement sans `matchMedia`), le réglage du moteur vaut.
    expect(resolveTheme("light", true, null)).toBe("light");
  });

  test("apply theme sets data-theme on the root element", () => {
    applyTheme("light", false, media(true));
    expect(document.documentElement.dataset["theme"]).toBe("light");
    applyTheme("light", true, media(true));
    expect(document.documentElement.dataset["theme"]).toBe("dark");
  });
});
