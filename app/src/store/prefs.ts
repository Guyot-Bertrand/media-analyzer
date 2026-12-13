// Préférences propres à l'interface (spec §3.5), hors du contrat : fichiers récents, densité des
// tableaux, thème « système », disposition des panneaux. Stockage local du navigateur en M6a
// (`localPrefs`), stockage de la coque Tauri en M6b.

/** Fichier ouvert récemment ; `size` : `null` si inconnue. `openedAt` : ms depuis l'époque Unix. */
export interface RecentFile {
  path: string;
  size: number | null;
  openedAt: number;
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
  layout: PanelLayout;
  hidden: { structure: boolean; data: boolean; report: boolean };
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
 * proportions de la maquette Main (1920 px : arbre 280 px, données 308 px, rapport 212 px).
 */
export const DEFAULT_PREFS: UiPrefs = {
  recent: [],
  density: "compact",
  themeFollowsSystem: false,
  layout: { structure: 15, data: 16, report: 20 },
  hidden: { structure: false, data: false, report: false },
};

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isPercent(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 100;
}

function readRecent(v: unknown): RecentFile[] {
  if (!Array.isArray(v)) return DEFAULT_PREFS.recent;
  const out: RecentFile[] = [];
  for (const r of v as unknown[]) {
    if (
      isObject(r) &&
      typeof r["path"] === "string" &&
      (r["size"] === null || (typeof r["size"] === "number" && Number.isFinite(r["size"]))) &&
      typeof r["openedAt"] === "number" &&
      Number.isFinite(r["openedAt"])
    ) {
      out.push({ path: r["path"], size: r["size"], openedAt: r["openedAt"] });
    }
  }
  return out.slice(0, MAX_RECENT);
}

function readLayout(v: unknown): PanelLayout {
  if (!isObject(v)) return DEFAULT_PREFS.layout;
  const { structure, data, report } = v;
  if (isPercent(structure) && isPercent(data) && isPercent(report)) {
    return { structure, data, report };
  }
  return DEFAULT_PREFS.layout;
}

function readHidden(v: unknown): UiPrefs["hidden"] {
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
  return {
    recent: readRecent(v["recent"]),
    density: density === "compact" || density === "comfortable" ? density : DEFAULT_PREFS.density,
    themeFollowsSystem: typeof follows === "boolean" ? follows : DEFAULT_PREFS.themeFollowsSystem,
    layout: readLayout(v["layout"]),
    hidden: readHidden(v["hidden"]),
  };
}

/**
 * Préférences dans `storage` (clé « ma.prefs.v1 ») ; valeur absente ou illisible, ou stockage
 * inaccessible ⇒ `DEFAULT_PREFS` ; 10 fichiers récents au plus.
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
        storage.setItem(PREFS_KEY, JSON.stringify({ ...p, recent: p.recent.slice(0, MAX_RECENT) }));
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
