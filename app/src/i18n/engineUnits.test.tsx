// Valeurs avec unité de la colonne d'interprétation (SYN.INTERP.01) : la partie décimale, à
// largeur fixe, est composée par le catalogue `engine.ftl`.
import { describe, expect, it } from "vitest";
import { covers } from "../test/covers";
import { makeBundles } from "./bundles";
import { translate } from "./I18nProvider";

const text = (locale: "fr" | "en", id: string, args: Record<string, number>): string =>
  translate(makeBundles(locale), id, args).replace(/[\u2068\u2069]/g, "").replace(/\s/g, " ");

describe("unités de l'interprétation", () => {
  it("écrit les décimales avec leurs zéros et le séparateur de la langue", () => {
    covers("SYN.INTERP.01");
    expect(text("fr", "syn-luminance-frac", { value: 0, frac: 50 })).toBe("0,0050 cd/m²");
    expect(text("en", "syn-luminance-frac", { value: 0, frac: 50 })).toBe("0.0050 cd/m²");
    expect(text("fr", "syn-mbps", { value: 25 })).toBe("25 Mb/s");
    expect(text("fr", "syn-chromaticity", { value: 0, frac: 5000 })).toBe("0,05000");
    expect(text("en", "syn-cpb-frac", { value: 1, frac: 5, seconds: 1, millis: 0 })).toBe("1.005 Mbit (1.000 s)");
    expect(text("en", "syn-cropped-size", { width: 1920, height: 1080 })).toBe("cropped picture: 1920 × 1080");
  });
});
