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
 *
 * Choix assumé : une valeur changée à la fois dans le dialogue et par le moteur entre-temps (format
 * d'une extension mémorisé à l'ouverture d'un fichier pendant que le dialogue la modifie ou la
 * retire) prend la valeur du dialogue, ce que l'utilisateur vient de demander. Ces valeurs sont
 * rendues dans `overridden` (chemins `section.clé…`) pour que le dialogue le dise ; une
 * modification égale à celle du moteur n'y est pas.
 */
export function mergeEdits<T>(base: T, edited: T, fresh: T): { value: T; overridden: string[] } {
  const overridden: string[] = [];
  const value = merge(base, edited, fresh, "", overridden) as T;
  return { value, overridden };
}

/** Valeur de [`mergeEdits`], sans les valeurs remplacées. */
export function applyEdits<T>(base: T, edited: T, fresh: T): T {
  return mergeEdits(base, edited, fresh).value;
}

function join(path: string, k: string): string {
  return path === "" ? k : `${path}.${k}`;
}

function merge(base: unknown, edited: unknown, fresh: unknown, path: string, overridden: string[]): unknown {
  if (sameValue(base, edited)) return fresh;
  if (!isPlain(base) || !isPlain(edited) || !isPlain(fresh)) {
    if (!sameValue(fresh, base) && !sameValue(fresh, edited)) overridden.push(path);
    return edited;
  }
  const out: Plain = { ...fresh };
  for (const k of new Set([...Object.keys(base), ...Object.keys(edited)])) {
    const inBase = Object.hasOwn(base, k);
    const inEdited = Object.hasOwn(edited, k);
    const inFresh = Object.hasOwn(fresh, k);
    if (inBase && !inEdited) {
      // Retirée dans le dialogue ; changée entre-temps par le moteur : retrait gardé, et dit.
      if (inFresh && !sameValue(fresh[k], base[k])) overridden.push(join(path, k));
      delete out[k];
    } else if (!inBase) {
      if (inFresh && !sameValue(fresh[k], edited[k])) overridden.push(join(path, k));
      out[k] = edited[k];
    } else if (!sameValue(base[k], edited[k])) {
      if (inFresh) out[k] = merge(base[k], edited[k], fresh[k], join(path, k), overridden);
      else {
        // Retirée entre-temps par le moteur, changée dans le dialogue : remise, et dit.
        overridden.push(join(path, k));
        out[k] = edited[k];
      }
    }
  }
  return out;
}
