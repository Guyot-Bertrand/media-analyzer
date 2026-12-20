// Clé longue d'une ligne clé / valeur : une seule ligne, coupée par une ellipse, son infobulle
// donne le texte complet (retour du porteur : « Index de présentation » passait à la ligne).
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { screen } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { renderWithApp } from "../../test/render";
import { KeyValue } from "./KeyValue";

describe("key value row", () => {
  test("a long key stays on one line with an ellipsis and keeps its tooltip", () => {
    renderWithApp(<KeyValue keyId="data-pres" tipId="data-pres-tip" value="12" />);
    const key = screen.getByTestId("kv-key");
    expect(key).toHaveTextContent("Index de présentation");
    expect(key.dataset["tip"]).toContain("Rang dans l’ordre d’affichage");
    const css = readFileSync(resolve(process.cwd(), "src/components/DataPanel/KeyValue.css"), "utf8");
    const rule = css.slice(css.indexOf(".kv-key {")).split("}")[0] ?? "";
    expect(rule).toContain("white-space: nowrap");
    expect(rule).toContain("overflow: hidden");
    expect(rule).toContain("text-overflow: ellipsis");
    expect(rule).not.toContain("overflow-wrap");
  });
});
