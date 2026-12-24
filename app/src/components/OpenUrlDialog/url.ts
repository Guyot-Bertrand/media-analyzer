// URL ouvrable (UI.URL.01) : validation de la forme saisie dans « Ouvrir une URL », et retrait des
// identifiants (`user:password@`) des récents quand le réglage « Ne pas mémoriser les identifiants
// dans les récents » le demande (sinon l'URL est montrée et gardée telle que saisie : l'outil sert au
// diagnostic). Le moteur reste seul juge de ce que l'URL désigne ; ici, seule la forme est vérifiée.

export type UrlCheck = { ok: true; url: string } | { ok: false; reason: "empty" | "scheme" | "syntax" };

const SCHEME = /^([a-zA-Z][a-zA-Z0-9+.-]*):/;

/**
 * Forme de `raw` : espaces de tête et de fin retirés ; `http` ou `https` seulement (autre schéma :
 * `scheme`) ; `syntax` sans « :// », avec un espace, sans hôte, ou si l'analyseur WHATWG (celui de
 * la crate `url` du moteur) la refuse. `url` rendue est la forme normalisée (schéma et hôte en
 * minuscules), identifiants compris : le moteur les reçoit, l'interface les montre.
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
 * `url` normalisée sans identifiants (`user:password@`), chaîne de requête gardée (réglage « Ne pas
 * mémoriser les identifiants dans les récents ») ; inchangée si elle ne s'analyse pas (repli :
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

/** Chemin d'une URL sans requête ni fragment. */
function pathOf(url: string): string {
  return /^[^?#]*/.exec(url)?.[0] ?? "";
}

/** URL d'une playlist HLS, d'après l'extension de son chemin (`.m3u8`). */
export function isHlsUrl(url: string): boolean {
  return /\.m3u8$/i.test(pathOf(url));
}

/** URL d'un manifeste DASH, d'après l'extension de son chemin (`.mpd`). */
export function isDashUrl(url: string): boolean {
  return /\.mpd$/i.test(pathOf(url));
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
