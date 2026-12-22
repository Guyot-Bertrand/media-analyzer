// Préférences propres à l'interface (spec §3.5), hors du contrat : fichiers récents, densité des
// tableaux, thème « système », base des valeurs de la vue Syntaxe, disposition des panneaux. Stockage local du navigateur en M6a
// (`localPrefs`), stockage de la coque Tauri en M6b.
import { stripUserinfo } from "../components/OpenUrlDialog/url";

/**
 * Fichier ouvert récemment, tel que l'hôte l'a vu à l'ouverture (`Host.stat`) : `size` et
 * `modifiedMs` (date de modification, ms depuis l'époque Unix) servent à signaler un fichier
 * modifié depuis ; `null` si inconnues. `openedAt` : ms depuis l'époque Unix.
 */
export interface RecentFile {
  path: string;
  size: number | null;
  modifiedMs: number | null;
  openedAt: number;
  /**
   * `"url"` : URL ouverte (`path` est l'URL, sans identifiants : jamais mémorisés, la rouvrir demande de
   * les ressaisir) ; `size` et `modifiedMs` valent `null`. Absent : fichier.
   */
  kind?: "file" | "url";
  /**
   * URL dont la dernière ouverture a ignoré une erreur de certificat (« Ignorer les erreurs de
   * certificat », NET.TLS.02) : pastille « certificat ignoré » des récents d'URL. Absent : non.
   */
  insecureTls?: boolean;
}

/** Tailles des panneaux, en % de la fenêtre. */
export interface PanelLayout {
  structure: number;
  data: number;
  report: number;
}

export interface UiPrefs {
  recent: RecentFile[];
  density: "compact" | "comfortable";
  themeFollowsSystem: boolean;
  /** Valeurs de la vue Syntaxe en hexadécimal à l'ouverture de la vue (SET.DISPLAY.01). */
  syntaxHex: boolean;
  layout: PanelLayout;
  /** Fenêtre d'ouverture : « Tous les fichiers » (au lieu des seuls fichiers ouvrables). */
  openShowAll: boolean;
  /** Fenêtre d'ouverture : afficher les fichiers et dossiers cachés. */
  openShowHidden: boolean;
  /**
   * Panneaux masqués (Ctrl+1/2/3). `null` : jamais choisi, d'après la largeur de la fenêtre
   * (repliés sur un écran de portable, maquette Portable).
   */
  hidden: PanelHidden | null;
}

/** Panneaux masqués (réduits à leur rail). */
export interface PanelHidden {
  structure: boolean;
  data: boolean;
  report: boolean;
}

export interface PrefsStorage {
  load(): UiPrefs;
  save(p: UiPrefs): void;
}

/** Clé des préférences dans le stockage local. */
const PREFS_KEY = "ma.prefs.v1";
/** Nombre de fichiers récents gardés. */
export const MAX_RECENT = 10;

/**
 * Valeurs par défaut : densité compacte (premier choix de la maquette Réglages) ; panneaux aux
 * proportions de la maquette Main (1920 px : arbre 280 px, données 308 px, rapport 212 px), masqués
 * d'après la largeur de la fenêtre tant que l'utilisateur n'a rien choisi.
 */
export const DEFAULT_PREFS: UiPrefs = Object.freeze({
  recent: Object.freeze([]) as unknown as RecentFile[],
  density: "compact",
  themeFollowsSystem: false,
  syntaxHex: false,
  layout: Object.freeze({ structure: 15, data: 16, report: 20 }),
  openShowAll: false,
  openShowHidden: false,
  hidden: null,
});

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isPercent(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 100;
}

/**
 * Fichiers récents gardés : un seul par chemin (la première entrée, la plus récente), 10 au plus.
 */
export function capRecent(recent: readonly RecentFile[]): RecentFile[] {
  const seen = new Set<string>();
  const out: RecentFile[] = [];
  for (const entry of recent) {
    // Jamais d'identifiants d'URL dans ce qui est mémorisé.
    const r = entry.kind === "url" ? { ...entry, path: stripUserinfo(entry.path) } : entry;
    if (seen.has(r.path)) continue;
    seen.add(r.path);
    out.push(r);
    if (out.length === MAX_RECENT) break;
  }
  return out;
}

function isFiniteOrNull(v: unknown): v is number | null {
  return v === null || (typeof v === "number" && Number.isFinite(v));
}

function readRecent(v: unknown): RecentFile[] {
  if (!Array.isArray(v)) return DEFAULT_PREFS.recent;
  const out: RecentFile[] = [];
  for (const r of v as unknown[]) {
    if (!isObject(r)) continue;
    const { path, size, openedAt } = r;
    const url = r["kind"] === "url";
    // Date de modification absente (préférences antérieures à la Tâche 21) : inconnue.
    const modifiedMs = r["modifiedMs"] ?? null;
    if (
      typeof path === "string" &&
      isFiniteOrNull(size) &&
      isFiniteOrNull(modifiedMs) &&
      typeof openedAt === "number" &&
      Number.isFinite(openedAt)
    ) {
      // Une URL relue des préférences perd d'éventuels identifiants (écrits par une version antérieure).
      const insecure = url && r["insecureTls"] === true ? { insecureTls: true } : {};
      out.push(url ? { path: stripUserinfo(path), size: null, modifiedMs: null, openedAt, kind: "url", ...insecure } : { path, size, modifiedMs, openedAt });
    }
  }
  return capRecent(out);
}

function readLayout(v: unknown): PanelLayout {
  if (!isObject(v)) return DEFAULT_PREFS.layout;
  const { structure, data, report } = v;
  // Panneaux qui ne tiennent pas ensemble dans la fenêtre : disposition par défaut.
  if (isPercent(structure) && isPercent(data) && isPercent(report) && structure + data + report <= 100) {
    return { structure, data, report };
  }
  return DEFAULT_PREFS.layout;
}

function readHidden(v: unknown): PanelHidden | null {
  if (!isObject(v)) return DEFAULT_PREFS.hidden;
  const { structure, data, report } = v;
  if (typeof structure === "boolean" && typeof data === "boolean" && typeof report === "boolean") {
    return { structure, data, report };
  }
  return DEFAULT_PREFS.hidden;
}

/** Préférences lues d'une valeur quelconque : chaque champ illisible prend sa valeur par défaut. */
export function readPrefs(v: unknown): UiPrefs {
  if (!isObject(v)) return DEFAULT_PREFS;
  const density = v["density"];
  const follows = v["themeFollowsSystem"];
  const syntaxHex = v["syntaxHex"];
  const showAll = v["openShowAll"];
  const showHidden = v["openShowHidden"];
  return {
    recent: readRecent(v["recent"]),
    density: density === "compact" || density === "comfortable" ? density : DEFAULT_PREFS.density,
    themeFollowsSystem: typeof follows === "boolean" ? follows : DEFAULT_PREFS.themeFollowsSystem,
    syntaxHex: typeof syntaxHex === "boolean" ? syntaxHex : DEFAULT_PREFS.syntaxHex,
    layout: readLayout(v["layout"]),
    openShowAll: typeof showAll === "boolean" ? showAll : DEFAULT_PREFS.openShowAll,
    openShowHidden: typeof showHidden === "boolean" ? showHidden : DEFAULT_PREFS.openShowHidden,
    hidden: readHidden(v["hidden"]),
  };
}

/**
 * Préférences dans `storage` (clé « ma.prefs.v1 ») ; valeur absente ou illisible, ou stockage
 * inaccessible ⇒ `DEFAULT_PREFS` ; 10 fichiers récents au plus, un par chemin.
 */
export function localPrefs(storage: Storage): PrefsStorage {
  return {
    load(): UiPrefs {
      try {
        const raw = storage.getItem(PREFS_KEY);
        return raw === null ? DEFAULT_PREFS : readPrefs(JSON.parse(raw));
      } catch {
        return DEFAULT_PREFS;
      }
    },
    save(p: UiPrefs): void {
      try {
        storage.setItem(PREFS_KEY, JSON.stringify({ ...p, recent: capRecent(p.recent) }));
      } catch (e) {
        // Stockage plein ou refusé : les préférences valent pour la session de l'onglet.
        console.error("ui prefs not saved", e);
      }
    },
  };
}

/** Préférences en mémoire (tests, et repli sans stockage local). */
export function memoryPrefs(initial: UiPrefs = DEFAULT_PREFS): PrefsStorage {
  let current = initial;
  return {
    load: () => current,
    save(p) {
      current = p;
    },
  };
}
