// Contraste WCAG 2.x entre deux couleurs `#rrggbb` (ou `#rgb`), et lecture des jetons de
// `docs/design/tokens.css` par thème : outils des tests du thème (UI.THEME.01), jamais importés par
// l'application.
import tokensCss from "@design/tokens.css?raw";

/** Canaux d'une couleur hexadécimale, de 0 à 1. */
function channels(color: string): [number, number, number] {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color.trim());
  if (m === null || m[1] === undefined) throw new Error(`couleur non hexadécimale : ${color}`);
  const hex = m[1].length === 3 ? [...m[1]].map((c) => c + c).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number];
}

/** Luminance relative (WCAG 2.x). */
function luminance(color: string): number {
  const [r, g, b] = channels(color).map((c) =>
    c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4,
  ) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Rapport de contraste de `fg` sur `bg`, de 1 à 21. */
export function contrast(fg: string, bg: string): number {
  const a = luminance(fg);
  const b = luminance(bg);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/**
 * Couleur `rgba(r, g, b, a)` posée sur le fond opaque `bg` (`#rrggbb`) : couleur obtenue, en
 * hexadécimal (fond hachuré ou teinté d'un jeton translucide).
 */
export function over(color: string, bg: string): string {
  const m = /^rgba\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*([\d.]+)\s*\)$/.exec(color.trim());
  if (m === null) throw new Error(`couleur non rgba : ${color}`);
  const a = Number(m[4]);
  const base = channels(bg);
  const hex = [1, 2, 3]
    .map((k, i) => Math.round(a * Number(m[k]) + (1 - a) * (base[i] ?? 0) * 255))
    .map((v) => v.toString(16).padStart(2, "0"))
    .join("");
  return `#${hex}`;
}

export type ThemeName = "dark" | "light";

/**
 * Jetons de couleur de chaque thème, lus dans `tokens.css` : ceux de `:root` (communs), puis ceux
 * du bloc du thème. Valeurs telles qu'écrites (hexadécimal ou fonction de couleur).
 */
export function themeTokens(): Record<ThemeName, Record<string, string>> {
  const css = tokensCss.replace(/\/\*[\s\S]*?\*\//g, "");
  const blocks = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].map((m) => ({
    selector: (m[1] ?? "").trim(),
    vars: Object.fromEntries(
      [...(m[2] ?? "").matchAll(/--([\w-]+)\s*:\s*([^;]+);/g)].map((v) => [v[1], (v[2] ?? "").trim()]),
    ) as Record<string, string>,
  }));
  const pick = (test: (sel: string) => boolean): Record<string, string> =>
    Object.assign({}, ...blocks.filter((b) => test(b.selector)).map((b) => b.vars)) as Record<
      string,
      string
    >;
  const common = pick((s) => s === ":root");
  return {
    dark: { ...common, ...pick((s) => s.includes('data-theme="dark"')) },
    light: { ...common, ...pick((s) => s.includes('data-theme="light"')) },
  };
}
