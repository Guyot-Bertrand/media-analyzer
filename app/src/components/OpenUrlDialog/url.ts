// URL ouvrable (UI.URL.01) : validation de la forme saisie dans « Ouvrir une URL », et retrait des
// identifiants (`user:password@`) avant toute mémorisation ou affichage. Le moteur reste seul juge de
// ce que l'URL désigne ; ici, seule la forme est vérifiée.

export type UrlCheck = { ok: true; url: string } | { ok: false; reason: "empty" | "scheme" | "syntax" };

const SCHEME = /^([a-zA-Z][a-zA-Z0-9+.-]*):/;

/**
 * Forme de `raw` : espaces de tête et de fin retirés ; `http` ou `https` seulement (autre schéma :
 * `scheme`) ; `syntax` sans « :// », avec un espace intérieur ou sans hôte.
 */
export function validateUrl(raw: string): UrlCheck {
  const url = raw.trim();
  if (url === "") return { ok: false, reason: "empty" };
  const m = SCHEME.exec(url);
  if (m === null) return { ok: false, reason: "syntax" };
  const scheme = (m[1] ?? "").toLowerCase();
  if (scheme !== "http" && scheme !== "https") return { ok: false, reason: "scheme" };
  if (/\s/.test(url) || !url.startsWith("//", m[0].length)) return { ok: false, reason: "syntax" };
  const authority = /^[^/?#]*/.exec(url.slice(m[0].length + 2))?.[0] ?? "";
  const host = authority.slice(authority.lastIndexOf("@") + 1);
  if (host === "" || host.startsWith(":")) return { ok: false, reason: "syntax" };
  return { ok: true, url };
}

/** `url` sans identifiants (`user:password@` après `://`) ; inchangée sans identifiants. */
export function stripUserinfo(url: string): string {
  return url.replace(/^([a-zA-Z][a-zA-Z0-9+.-]*:\/\/)[^/?#]*@/, "$1");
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
