// URL ouvrable (UI.URL.01) : validation de la forme saisie dans « Ouvrir une URL », et retrait des
// identifiants (`user:password@`) avant toute mémorisation ou affichage. Le moteur reste seul juge de
// ce que l'URL désigne ; ici, seule la forme est vérifiée.

export type UrlCheck = { ok: true; url: string } | { ok: false; reason: "empty" | "scheme" | "syntax" };

const SCHEME = /^([a-zA-Z][a-zA-Z0-9+.-]*):/;

/**
 * Forme de `raw` : espaces de tête et de fin retirés ; `http` ou `https` seulement (autre schéma :
 * `scheme`) ; `syntax` sans « :// », avec un espace, sans hôte, ou si l'analyseur WHATWG (celui de
 * la crate `url` du moteur) la refuse. `url` rendue est la forme normalisée (schéma et hôte en
 * minuscules), identifiants compris : le moteur les reçoit, l'interface ne les montre jamais.
 */
export function validateUrl(raw: string): UrlCheck {
  const url = raw.trim();
  if (url === "") return { ok: false, reason: "empty" };
  const m = SCHEME.exec(url);
  if (m === null) return { ok: false, reason: "syntax" };
  const scheme = (m[1] ?? "").toLowerCase();
  if (scheme !== "http" && scheme !== "https") return { ok: false, reason: "scheme" };
  if (/\s/.test(url) || !url.startsWith("//", m[0].length)) return { ok: false, reason: "syntax" };
  try {
    const parsed = new URL(url);
    if (parsed.hostname === "") return { ok: false, reason: "syntax" };
    return { ok: true, url: parsed.href };
  } catch {
    return { ok: false, reason: "syntax" };
  }
}

/**
 * `url` normalisée sans identifiants (`user:password@`) ; inchangée si elle ne s'analyse pas (repli :
 * retrait de ce qui précède le dernier `@` de l'autorité).
 */
export function stripUserinfo(url: string): string {
  try {
    const parsed = new URL(url);
    if (parsed.username === "" && parsed.password === "") return url;
    parsed.username = "";
    parsed.password = "";
    return parsed.href;
  } catch {
    return url.replace(/^([a-zA-Z][a-zA-Z0-9+.-]*:\/\/)[^/?#]*@/, "$1");
  }
}

/** Nom et hôte d'une URL pour une liste : dernier segment du chemin (sans requête), hôte (port compris). */
export function urlParts(url: string): { name: string; host: string } {
  const bare = stripUserinfo(url);
  const m = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/([^/?#]*)([^?#]*)/.exec(bare);
  if (m === null) return { name: bare, host: "" };
  const host = m[1] ?? "";
  const path = m[2] ?? "";
  const name = path.slice(path.lastIndexOf("/") + 1);
  return { name: name === "" ? host : name, host };
}

/** Schémas « spéciaux » (WHATWG) : leur autorité se lit aussi sans `//` ou avec une seule barre ou plus de deux (`http:user@hôte`, `https:/user@hôte`,
 * `https:\\\\user@hôte`). */
const SPECIAL_SCHEME = /(?<![a-zA-Z0-9+.-])(?:https?|wss?|ftp|file):/i;
/** Même schéma, en fin de texte (juste avant les barres de l'autorité). */
const SPECIAL_SCHEME_END = /(?<![a-zA-Z0-9+.-])(?:https?|wss?|ftp|file):$/i;

/**
 * `text` sans les identifiants des URL qu'il contient (`https://user:secret@hôte/` devient
 * `https://hôte/`) : message d'erreur, nom ou ligne de playlist venus du moteur, jamais montrés tels
 * quels s'ils peuvent citer une URL. Reconnaît aussi les formes que lit un analyseur d'URL : référence
 * sans schéma (`//user@hôte`), `\` pour `/`, tabulation ou retour chariot dans l'URL, schéma spécial
 * sans `//` (`http:user@hôte`). Parcours linéaire (chaque `@` regarde en arrière jusqu'au `@`
 * précédent au plus), sans expression à retour arrière.
 */
export function hideUserinfo(text: string): string {
  const STOP = " \n/\\?#@";
  let out = "";
  let last = 0;
  for (let k = text.indexOf("@"); k >= 0; k = text.indexOf("@", k + 1)) {
    // Début de l'autorité candidate : premier séparateur avant le `@`.
    let j = k - 1;
    while (j >= last && !STOP.includes(text.charAt(j))) j--;
    let from = -1;
    // Même autorité que le `@` masqué juste avant (`user:p@ss@hôte`) : seul le dernier `@` la clôt.
    if (j < last && last > 0 && text.charAt(last - 1) === "@") {
      last = k + 1;
      continue;
    }
    const slash = (c: string): boolean => c === "/" || c === "\\";
    // Barres avant l'autorité candidate : deux au moins, ou un schéma spécial devant (`https:/`,
    // `https:\\\\`, `https:///` se lisent tous comme `https://`).
    let s = j;
    while (s >= last && slash(text.charAt(s))) s--;
    if (s < j && (j - s >= 2 || SPECIAL_SCHEME_END.test(text.slice(Math.max(0, s - 6), s + 1)))) from = j + 1;
    else {
      // `http:user:pass@hôte` : premier schéma spécial du candidat (mots fixes, sans retour arrière).
      const start = j + 1;
      const m = SPECIAL_SCHEME.exec(text.slice(start, k));
      if (m !== null) from = start + m.index + m[0].length;
    }
    if (from >= 0) {
      out += text.slice(last, from);
      last = k + 1;
    }
  }
  return last === 0 ? text : out + text.slice(last);
}
