// Formats imposés par extension (`formats.extensions` des réglages) saisis dans les réglages :
// extension en minuscules, sans point de tête ni espaces autour, comme le moteur la range ; une
// extension vide, ou deux saisies qui donnent la même extension (« .TS » et « ts »), sont
// refusées à la saisie (report 05) au lieu d'être écrasées sans bruit par le moteur.
import type { FormatChoice } from "@contract";

/** Extension rangée par le moteur : sans espaces autour, sans point de tête, en minuscules. */
export function normalizeExtension(ext: string): string {
  return ext.trim().replace(/^\.+/, "").trim().toLowerCase();
}

/**
 * Associations saisies → `formats.extensions`. Erreurs, dans l'ordre de la saisie : `empty`
 * (extension vide une fois normalisée ; `ext` : la saisie telle quelle), `collision` (plusieurs
 * saisies pour la même extension ; `ext` : l'extension normalisée, dite une fois). `value` garde
 * la première saisie d'une extension en collision, jamais une extension vide.
 */
export function normalizeExtensions(input: { ext: string; format: FormatChoice }[]): {
  value: Record<string, FormatChoice>;
  errors: { ext: string; kind: "empty" | "collision" }[];
} {
  const value: Record<string, FormatChoice> = {};
  const errors: { ext: string; kind: "empty" | "collision" }[] = [];
  const collided = new Set<string>();
  for (const { ext, format } of input) {
    const key = normalizeExtension(ext);
    if (key === "") {
      errors.push({ ext, kind: "empty" });
    } else if (Object.hasOwn(value, key)) {
      if (!collided.has(key)) errors.push({ ext: key, kind: "collision" });
      collided.add(key);
    } else {
      value[key] = format;
    }
  }
  return { value, errors };
}
