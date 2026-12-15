import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import { covers } from "../../test/covers";
import { LED_STATES, Led } from "./Led";

/** Géométrie d'une LED : chemins et cercles, sans couleur ni remplissage. */
function geometry(svg: SVGElement): string {
  return [...svg.querySelectorAll("path, circle")]
    .map((el) =>
      el.tagName === "path"
        ? `path ${el.getAttribute("d")}`
        : `circle ${el.getAttribute("r")} ${el.getAttribute("stroke-dasharray") ?? ""}`,
    )
    .join(" | ");
}

test("led renders six distinct shapes", () => {
  covers("UI.STATE.01");
  render(
    <I18nProvider locale="fr">
      {LED_STATES.map((s) => (
        <Led key={s} state={s} label={`led ${s}`} />
      ))}
    </I18nProvider>,
  );
  const shapes = LED_STATES.map((s) => {
    const led = screen.getByRole("img", { name: `led ${s}` });
    const svg = led.querySelector("svg");
    expect(svg, s).not.toBeNull();
    // Couleur par variable du thème, jamais en dur.
    for (const el of svg?.querySelectorAll("[fill], [stroke]") ?? []) {
      for (const attr of ["fill", "stroke"]) {
        const v = el.getAttribute(attr);
        if (v !== null) expect(v, `${s} ${attr}`).toMatch(/^(none|var\(--[\w-]+\))$/);
      }
    }
    // Couleur retirée (niveaux de gris) : la géométrie seule distingue les six états.
    return geometry(svg as SVGElement);
  });
  expect(new Set(shapes).size).toBe(6);
  expect(screen.getByRole("img", { name: "led ok" })).toHaveAttribute("data-state", "ok");
});

test("led takes its size and its accessible name", () => {
  render(
    <I18nProvider locale="fr">
      <Led state="warn" size={20} label="Avertissement de test" />
    </I18nProvider>,
  );
  const led = screen.getByRole("img", { name: "Avertissement de test" });
  expect(led.querySelector("svg")).toHaveAttribute("width", "20");
  expect(led.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
});
