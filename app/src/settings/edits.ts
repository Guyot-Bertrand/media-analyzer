// Modifications du dialogue des réglages appliquées aux réglages relus juste avant l'écriture
// (`saveSettings`) : seuls les champs que l'utilisateur a changés depuis l'ouverture du dialogue
// remplacent ceux du moteur ; ce que le moteur a changé entre-temps sur les autres champs (format
// mémorisé pour une extension à l'ouverture d'un fichier, langue choisie dans la barre d'état) est
// gardé. Les tables (sections, `formats.extensions`) se comparent clé par clé, les listes en entier.

type Plain = Record<string, unknown>;

function isPlain(v: unknown): v is Plain {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Égalité de valeur (JSON) : tables sans ordre des clés, listes dans l'ordre. */
export function sameValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((v, i) => sameValue(v, b[i]));
  }
  if (isPlain(a) && isPlain(b)) {
    const ka = Object.keys(a);
    return ka.length === Object.keys(b).length && ka.every((k) => Object.hasOwn(b, k) && sameValue(a[k], b[k]));
  }
  return false;
}

/**
 * `fresh` (réglages relus) avec les modifications qui mènent de `base` (réglages montrés à
 * l'ouverture du dialogue) à `edited` (réglages du dialogue) : valeur inchangée ⇒ celle de
 * `fresh` ; clé ajoutée, retirée ou changée d'une table ⇒ appliquée à la table de `fresh` ; autre
 * valeur changée (nombre, liste, table remplaçant `null`) ⇒ celle d'`edited`.
 */
export function applyEdits<T>(base: T, edited: T, fresh: T): T {
  return merge(base, edited, fresh) as T;
}

function merge(base: unknown, edited: unknown, fresh: unknown): unknown {
  if (sameValue(base, edited)) return fresh;
  if (!isPlain(base) || !isPlain(edited) || !isPlain(fresh)) return edited;
  const out: Plain = { ...fresh };
  for (const k of new Set([...Object.keys(base), ...Object.keys(edited)])) {
    const inBase = Object.hasOwn(base, k);
    const inEdited = Object.hasOwn(edited, k);
    if (inBase && !inEdited) delete out[k];
    else if (!inBase) out[k] = edited[k];
    else if (!sameValue(base[k], edited[k])) out[k] = Object.hasOwn(fresh, k) ? merge(base[k], edited[k], fresh[k]) : edited[k];
  }
  return out;
}
