// Pseudo-localisation : voyelles accentuées, texte allongé d'au moins 30 % et encadré de ⟦…⟧,
// pour repérer les textes en dur (non transformés) et les débordements (I18N.PSEUDO.01).

const ACCENTS: Record<string, string> = {
  a: "á", e: "é", i: "í", o: "ó", u: "ú", y: "ý",
  A: "Á", E: "É", I: "Í", O: "Ó", U: "Ú", Y: "Ý",
  c: "ç", C: "Ç", n: "ñ", N: "Ñ",
};
const VOWELS = new Set(["a", "e", "i", "o", "u", "y", "A", "E", "I", "O", "U", "Y"]);

/**
 * Accentue et allonge un fragment de texte sans placeable : chaque voyelle est doublée tant que
 * l'allongement n'atteint pas 30 % des lettres ; le reste éventuel est complété par des « ~ ».
 */
export function stretch(text: string): string {
  const letters = [...text].filter((c) => /\p{L}/u.test(c)).length;
  const target = Math.ceil(letters * 0.3);
  let added = 0;
  let out = "";
  for (const c of text) {
    const a = ACCENTS[c] ?? c;
    out += a;
    if (VOWELS.has(c) && added < target) {
      out += a;
      added += 1;
    }
  }
  return out + "~".repeat(target - added);
}

/** Encadrement de la pseudo-langue, appliqué au message entier. */
export function bracket(text: string): string {
  return `⟦${text}⟧`;
}

/**
 * Pseudo-localise un texte au format Fluent : les placeables (`{ … }`, accolades imbriquées
 * comprises) restent intacts, le texte autour est accentué et allongé, le tout encadré de ⟦…⟧.
 */
export function pseudoize(text: string): string {
  let out = "";
  let plain = "";
  let depth = 0;
  for (const c of text) {
    if (depth === 0 && c !== "{") {
      plain += c;
      continue;
    }
    if (depth === 0) {
      out += stretch(plain);
      plain = "";
    }
    out += c;
    if (c === "{") depth += 1;
    else if (c === "}") depth -= 1;
  }
  return bracket(out + stretch(plain));
}
