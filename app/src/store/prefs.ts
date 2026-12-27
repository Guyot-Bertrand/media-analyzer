// Préférences propres à l'interface (spec §3.5), hors du contrat : fichiers récents (et « Ne pas
// mémoriser les identifiants dans les récents », Réglages › Réseau), segment d'initialisation
// désigné pour les fragments d'un dossier (M8b, sous le même réglage), densité des tableaux, thème
// « système », base des valeurs et panneaux ouverts de la vue Syntaxe, disposition des panneaux. Stockage local du navigateur en M6a
// (`localPrefs`), stockage de la coque Tauri en M6b.
import type { DownloadDest } from "@contract";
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
   * `"url"` : URL ouverte (`path` est l'URL entière, identifiants `user:pass@` et chaîne de requête
   * compris, rouverte sans ressaisie ; sans `user:pass@` si `forgetUrlCredentials`) ; `size` et
   * `modifiedMs` valent `null`. Absent : fichier.
   */
  kind?: "file" | "url";
  /**
   * URL dont la dernière ouverture a ignoré une erreur de certificat (« Ignorer les erreurs de
   * certificat », NET.TLS.02) : pastille « certificat ignoré » des récents d'URL. Absent : non.
   */
  insecureTls?: boolean;
  /**
   * Fichier téléchargé (« Télécharger puis ouvrir », NET.DL.01, NET.DL.02) : URL d'origine,
   * montrée dans l'infobulle de la ligne (sans `user:pass@` si `forgetUrlCredentials`). Absent :
   * fichier ouvert tel quel.
   */
  origin?: string;
}

/**
 * Segment d'initialisation désigné pour les fragments fMP4 d'un dossier (M8b, UI.MP4.FRAG.01) :
 * `folder` est le dossier du fragment (chemin terminé par « / », ou URL sans identifiants, sans
 * requête ni nom), `init` le chemin ou l'URL désigné, entière (identifiants compris) sauf si
 * `forgetUrlCredentials`.
 */
export interface FragmentInitPref {
  folder: string;
  init: string;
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
  /** Onglet Syntaxe : vue brute ouverte à droite de la fiche. */
  syntaxRaw: boolean;
  /** Onglet Syntaxe : octets ouverts sous la fiche. `null` : jamais choisi, d'après la hauteur de la fenêtre. */
  syntaxHexPanel: boolean | null;
  layout: PanelLayout;
  /** Fenêtre d'ouverture : « Tous les fichiers » (au lieu des seuls fichiers ouvrables). */
  openShowAll: boolean;
  /** Fenêtre d'ouverture : afficher les fichiers et dossiers cachés. */
  openShowHidden: boolean;
  /**
   * « Ne pas mémoriser les identifiants dans les récents » (Réglages › Réseau) : `user:pass@` retiré
   * des URL récentes avant leur écriture, chaîne de requête gardée. Défaut : non (l'outil sert au
   * diagnostic, l'URL est gardée telle que saisie).
   */
  forgetUrlCredentials: boolean;
  /**
   * Panneaux masqués ou montrés par l'utilisateur (Ctrl+1/2/3), un choix par panneau. Panneau absent, ou
   * `null` : jamais choisi, d'après la fenêtre et l'onglet (`shownHidden`).
   */
  hidden: PanelChoices | null;
  /** Carte des octets de l'onglet Boîtes repliée (Alt+M, M8b). */
  boxMapFolded: boolean;
  /** Frise des fragments de l'onglet Segments repliée (M8b). */
  timelineFolded: boolean;
  /** Segments d'initialisation désignés par dossier, le plus récent en tête (M8b). */
  fragmentInits: FragmentInitPref[];
  /**
   * Destination de « Télécharger puis ouvrir » (NET.DL.01) : espace de travail (défaut) ou
   * dossier Téléchargements ; le dernier choix est retenu.
   */
  downloadDest: DownloadDest;
}

/** Panneaux masqués (réduits à leur rail). */
export interface PanelHidden {
  structure: boolean;
  data: boolean;
  report: boolean;
}

/** Panneaux que l'utilisateur a lui-même masqués ou rouverts ; jamais un état par défaut. */
export type PanelChoices = Partial<PanelHidden>;

export interface PrefsStorage {
  load(): UiPrefs;
  save(p: UiPrefs): void;
}

/** Clé des préférences dans le stockage local. */
const PREFS_KEY = "ma.prefs.v1";
/** Nombre de fichiers récents gardés. */
export const MAX_RECENT = 10;
/** Nombre de dossiers dont le segment d'initialisation est gardé. */
export const MAX_FRAGMENT_INITS = 20;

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
  syntaxRaw: true,
  syntaxHexPanel: null,
  layout: Object.freeze({ structure: 15, data: 16, report: 20 }),
  openShowAll: false,
  openShowHidden: false,
  forgetUrlCredentials: false,
  hidden: null,
  boxMapFolded: false,
  timelineFolded: false,
  fragmentInits: Object.freeze([]) as unknown as FragmentInitPref[],
  downloadDest: "workspace",
});

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isPercent(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 100;
}

/** Chemin mémorisé d'une URL récente : entière, ou sans `user:pass@` si `forgetCredentials`. */
export function recentUrlPath(url: string, forgetCredentials: boolean): string {
  return forgetCredentials ? stripUserinfo(url) : url;
}

/**
 * Fichiers récents gardés : un seul par chemin (la première entrée, la plus récente), 10 au plus ;
 * URL sans `user:pass@` si `forgetCredentials` (réglage « Ne pas mémoriser les identifiants dans
 * les récents »).
 */
export function capRecent(recent: readonly RecentFile[], forgetCredentials = false): RecentFile[] {
  const seen = new Set<string>();
  const out: RecentFile[] = [];
  for (const entry of recent) {
    const bare = entry.kind === "url" && forgetCredentials ? { ...entry, path: stripUserinfo(entry.path) } : entry;
    const r = bare.origin !== undefined && forgetCredentials ? { ...bare, origin: stripUserinfo(bare.origin) } : bare;
    if (seen.has(r.path)) continue;
    seen.add(r.path);
    out.push(r);
    if (out.length === MAX_RECENT) break;
  }
  return out;
}

/**
 * Dossier d'un fragment : chemin jusqu'au dernier « / » compris ; d'une URL, sans identifiants,
 * chaîne de requête ni fragment (la clé de la mémorisation ne garde jamais de secret).
 */
export function folderOf(path: string): string {
  const url = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(path);
  const bare = url ? (/^[^?#]*/.exec(stripUserinfo(path))?.[0] ?? path) : path;
  return bare.slice(0, bare.lastIndexOf("/") + 1);
}

/** Segment d'initialisation mémorisé pour le dossier du fragment `path`, ou `null`. */
export function rememberedInit(list: readonly FragmentInitPref[], path: string): string | null {
  const folder = folderOf(path);
  return list.find((e) => e.folder === folder)?.init ?? null;
}

/**
 * Inits gardés : un par dossier (le premier, le plus récent), `MAX_FRAGMENT_INITS` au plus ; URL
 * sans `user:pass@` si `forgetCredentials` (même réglage que les récents, F18).
 */
export function capFragmentInits(list: readonly FragmentInitPref[], forgetCredentials = false): FragmentInitPref[] {
  const seen = new Set<string>();
  const out: FragmentInitPref[] = [];
  for (const entry of list) {
    if (seen.has(entry.folder)) continue;
    seen.add(entry.folder);
    out.push(forgetCredentials ? { folder: entry.folder, init: stripUserinfo(entry.init) } : entry);
    if (out.length === MAX_FRAGMENT_INITS) break;
  }
  return out;
}

function readFragmentInits(v: unknown, forgetCredentials: boolean): FragmentInitPref[] {
  if (!Array.isArray(v)) return DEFAULT_PREFS.fragmentInits;
  const out: FragmentInitPref[] = [];
  for (const e of v as unknown[]) {
    if (isObject(e) && typeof e["folder"] === "string" && typeof e["init"] === "string" && e["init"] !== "") {
      out.push({ folder: e["folder"], init: e["init"] });
    }
  }
  return capFragmentInits(out, forgetCredentials);
}

function isFiniteOrNull(v: unknown): v is number | null {
  return v === null || (typeof v === "number" && Number.isFinite(v));
}

function readRecent(v: unknown, forgetCredentials: boolean): RecentFile[] {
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
      const insecure = url && r["insecureTls"] === true ? { insecureTls: true } : {};
      const origin = !url && typeof r["origin"] === "string" && r["origin"] !== "" ? { origin: r["origin"] } : {};
      out.push(url ? { path, size: null, modifiedMs: null, openedAt, kind: "url", ...insecure } : { path, size, modifiedMs, openedAt, ...origin });
    }
  }
  return capRecent(out, forgetCredentials);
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

function readHidden(v: unknown): PanelChoices | null {
  if (!isObject(v)) return DEFAULT_PREFS.hidden;
  const out: PanelChoices = {};
  for (const id of ["structure", "data", "report"] as const) {
    const chosen = v[id];
    if (typeof chosen === "boolean") out[id] = chosen;
  }
  return Object.keys(out).length === 0 ? DEFAULT_PREFS.hidden : out;
}

/** Préférences lues d'une valeur quelconque : chaque champ illisible prend sa valeur par défaut. */
export function readPrefs(v: unknown): UiPrefs {
  if (!isObject(v)) return DEFAULT_PREFS;
  const density = v["density"];
  const follows = v["themeFollowsSystem"];
  const syntaxHex = v["syntaxHex"];
  const raw = v["syntaxRaw"];
  const hexPanel = v["syntaxHexPanel"];
  const showAll = v["openShowAll"];
  const showHidden = v["openShowHidden"];
  const forget = v["forgetUrlCredentials"];
  const mapFolded = v["boxMapFolded"];
  const timelineFolded = v["timelineFolded"];
  const dest = v["downloadDest"];
  const forgetUrlCredentials = typeof forget === "boolean" ? forget : DEFAULT_PREFS.forgetUrlCredentials;
  return {
    recent: readRecent(v["recent"], forgetUrlCredentials),
    density: density === "compact" || density === "comfortable" ? density : DEFAULT_PREFS.density,
    themeFollowsSystem: typeof follows === "boolean" ? follows : DEFAULT_PREFS.themeFollowsSystem,
    syntaxHex: typeof syntaxHex === "boolean" ? syntaxHex : DEFAULT_PREFS.syntaxHex,
    syntaxRaw: typeof raw === "boolean" ? raw : DEFAULT_PREFS.syntaxRaw,
    syntaxHexPanel: typeof hexPanel === "boolean" ? hexPanel : DEFAULT_PREFS.syntaxHexPanel,
    layout: readLayout(v["layout"]),
    openShowAll: typeof showAll === "boolean" ? showAll : DEFAULT_PREFS.openShowAll,
    openShowHidden: typeof showHidden === "boolean" ? showHidden : DEFAULT_PREFS.openShowHidden,
    forgetUrlCredentials,
    hidden: readHidden(v["hidden"]),
    boxMapFolded: typeof mapFolded === "boolean" ? mapFolded : DEFAULT_PREFS.boxMapFolded,
    timelineFolded: typeof timelineFolded === "boolean" ? timelineFolded : DEFAULT_PREFS.timelineFolded,
    fragmentInits: readFragmentInits(v["fragmentInits"], forgetUrlCredentials),
    downloadDest: dest === "workspace" || dest === "downloads" ? dest : DEFAULT_PREFS.downloadDest,
  };
}

/**
 * Préférences dans `storage` (clé « ma.prefs.v1 ») ; valeur absente ou illisible, ou stockage
 * inaccessible ⇒ `DEFAULT_PREFS` ; 10 fichiers récents au plus, un par chemin, 20 inits de
 * fragments au plus, un par dossier (URL sans `user:pass@` si `forgetUrlCredentials`).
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
        storage.setItem(
          PREFS_KEY,
          JSON.stringify({
            ...p,
            recent: capRecent(p.recent, p.forgetUrlCredentials),
            fragmentInits: capFragmentInits(p.fragmentInits, p.forgetUrlCredentials),
          }),
        );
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
