// Sondes et parcours des balayages de l'interface (infobulles, tabulation, pseudo-langue), communs
// au pont (Playwright, `sweep.ts`) et à la fenêtre Tauri (WebdriverIO, `tests/tauri/sweeps.e2e.ts`).
// Les sondes s'exécutent dans la page : chacune est autonome (sérialisée par `page.evaluate` ou
// `browser.execute`, elle ne lit rien du module) et prend un seul argument, une chaîne. Le parcours
// des états de l'écran principal et le tour de tabulation passent par un `SweepDriver`, que chaque
// banc fournit. Aucun import de Playwright ni de WebdriverIO ici.

/** Onglets de la vue centrale (identifiants des boutons d'onglet). */
export const CENTRAL_TABS = ["video", "syntax", "transport", "bitrate"] as const;
/** Rubriques du panneau Données. */
export const DATA_TABS = ["seq", "ts"] as const;

/** Largeurs balayées sur le pont : sous `NARROW_WIDTH` (écran étroit), à elle et au-delà. */
export const SWEEP_VIEWPORTS = [
  { width: 1280, height: 800 },
  { width: 1600, height: 900 },
  { width: 1920, height: 1080 },
] as const;

/** Zones de l'écran principal que la tabulation doit toutes atteindre (`focused().area`). */
export const MAIN_AREAS = ["menus", "toolbar", "panel-structure", "view", "panel-data", "thumbnails", "panel-report", "statusbar"];

/** Garde : nombre maximal d'arrêts de tabulation parcourus pour un état de l'écran. */
const MAX_TAB_STOPS = 400;

/** Ce qu'un banc sait faire dans la page, pour les parcours communs. */
export interface SweepDriver {
  /** Exécute la sonde `probe(arg)` dans la page et rend son résultat. */
  run<R>(probe: (arg: string) => R, arg: string): Promise<R>;
  /** Clic sur le premier élément de `selector`. */
  click(selector: string): Promise<void>;
  /** Appui sur Tab. */
  tab(): Promise<void>;
  /** Appui sur Échap. */
  escape(): Promise<void>;
  /** Pointeur hors de l'écran (infobulle ouverte par un clic refermée). */
  pointerAway(): Promise<void>;
  /** Attend que `probe(arg)` rende vrai ; échec avec `what`. */
  waitFor(what: string, probe: (arg: string) => boolean, arg: string): Promise<void>;
  /** Attend que `cond` (côté test, sondes comprises) rende vrai ; échec avec `what`. */
  until(what: string, cond: () => Promise<boolean>): Promise<void>;
}

/** Vrai si la vue centrale `tab` a affiché son contenu. */
export function centralReady(tab: string): boolean {
  const shown = (s: string): boolean => document.querySelector(s)?.checkVisibility() === true;
  switch (tab) {
    case "video":
      return shown('[data-testid="video-info"]');
    case "syntax":
      return shown('[data-testid="syntax-sub-au"]') && shown('[data-testid="syntax-el"]');
    case "transport":
      return shown('[data-testid="tr-row"]');
    case "bitrate":
      return (
        document.querySelector('[data-testid="br-state"]')?.getAttribute("data-run") === "complete" &&
        document.querySelector('[data-testid="br-plot"]')?.getAttribute("data-ready") === "true"
      );
    default:
      return false;
  }
}

/** Vrai si la rubrique `tab` du panneau Données a affiché ses valeurs. */
export function dataReady(tab: string): boolean {
  const key = tab === "seq" ? "data-pres" : "data-pid";
  return document.querySelector(`[data-testid="data-panel"] [data-testid="kv"][data-key="${key}"]`)?.checkVisibility() === true;
}

/** Sélecteurs des bascules de panneaux de la barre d'outils encore repliés (rien : tout est ouvert). */
export function foldedPanels(): string[] {
  return [...document.querySelectorAll('.panel-toggle[aria-pressed="false"]')].map(
    (el) => `.panel-toggle[aria-label="${el.getAttribute("aria-label") ?? ""}"]`,
  );
}

/** Vrai si l'élément `selector` existe. */
export function exists(selector: string): boolean {
  return document.querySelector(selector) !== null;
}

/** Vrai si l'élément `selector` n'existe pas. */
export function absent(selector: string): boolean {
  return document.querySelector(selector) === null;
}

/** Écran d'accueil. */
export const WELCOME = '[data-testid="welcome"]';

/** Ferme le fichier (menu Fichier, 3e entrée, après « Ouvrir une URL… ») : accueil, avec le fichier dans les récents. */
export async function closeFile(d: SweepDriver): Promise<void> {
  await d.click(".titlebar-menus .menu:first-child .menu-button");
  await d.click(".titlebar-menus .menu:first-child .menu-list > :nth-child(3)");
  await d.waitFor("accueil", exists, WELCOME);
  await d.waitFor("fichier récent", exists, '[data-testid="recent-row"]');
}

/** Fenêtre des réglages et ses sections (`SETTINGS_SECTIONS`). */
export const SETTINGS = '[data-testid="settings-dialog"]';
const SETTINGS_SECTIONS = ["display", "logs", "tr101290", "video", "conformance"] as const;

/**
 * Ouvre les réglages (bouton de la barre d'outils) et appelle `sweep` sur chaque section chargée
 * (« réglages:section ») ; les referme (Échap).
 */
export async function eachSection(d: SweepDriver, sweep: (state: string) => Promise<void>): Promise<void> {
  await d.click('[data-testid="toolbar-settings"]');
  for (const s of SETTINGS_SECTIONS) {
    await d.waitFor("réglages ouverts", exists, SETTINGS);
    await d.click(`${SETTINGS} [role="tab"][id$="-tab-${s}"]`);
    await d.waitFor(`section ${s} chargée`, exists, `${SETTINGS} [role="tabpanel"][aria-labelledby$="-tab-${s}"]`);
    await d.pointerAway();
    await sweep(`réglages:${s}`);
  }
  await d.escape();
  await d.waitFor("réglages fermés", absent, SETTINGS);
}

/**
 * Appelle `sweep` dans chaque état de l'écran principal (« disposition:vue/rubrique », p. ex.
 * `ouverts:syntax/ts`), contenus chargés : dans la disposition par défaut (panneaux repliés sur un
 * écran étroit : vue centrale seule), puis, si des panneaux étaient repliés, tous ouverts. Rend
 * l'écran sur la vue Vidéo et la rubrique Séquence / Image, tous les panneaux ouverts.
 */
export async function eachState(d: SweepDriver, sweep: (state: string) => Promise<void>): Promise<void> {
  const folded = await d.run(foldedPanels, "");
  const layouts = folded.length === 0 ? ["ouverts"] : ["défaut", "ouverts"];
  for (const layout of layouts) {
    if (layout === "ouverts") for (const toggle of folded) await d.click(toggle);
    for (const central of CENTRAL_TABS) {
      await d.click(`#tab-${central}`);
      await d.waitFor(`vue ${central} chargée`, centralReady, central);
      const withData = await d.run(exists, '[data-testid="data-panel"]');
      for (const data of withData ? DATA_TABS : [null]) {
        if (data !== null) {
          await d.click(`#data-tab-${data}`);
          await d.waitFor(`rubrique ${data} chargée`, dataReady, data);
        }
        // Infobulle éventuellement ouverte par le clic : fermée (pointeur hors de l'écran).
        await d.pointerAway();
        await sweep(`${layout}:${central}/${data ?? "-"}`);
      }
    }
  }
  await d.click("#tab-video");
  await d.click("#data-tab-seq");
}

/** Menu de la barre de menus (rang de 1) : Fichier, Affichage, Analyse, Aide. */
const MENU = (n: number): string => `.titlebar-menus .menu:nth-child(${n}) .menu-button`;

/** Ce que `eachPopup` ouvre : panneau des récents, menus Analyse et Aide, dialogues de l'Aide. */
export type PopupKind = "panel" | "menu" | "dialog";

/**
 * Ouvre tour à tour les panneaux et dialogues de l'écran principal (fichier ouvert, au moins un
 * fichier récent) et appelle `sweep(état, racine, genre)` : panneau des fichiers récents, menus
 * Analyse et Aide ouverts, dialogues « Raccourcis clavier », « Exporter un diagnostic » et « À propos ».
 * Chacun est refermé (Échap) avant le suivant.
 */
export async function eachPopup(
  d: SweepDriver,
  sweep: (state: string, root: string, kind: PopupKind) => Promise<void>,
): Promise<void> {
  const SHELL_ROOT = '[data-testid="shell"]';
  await d.click('[data-testid="toolbar-recent"]');
  await d.waitFor("récents lus", exists, '[data-testid="recent-panel"] [data-testid="recent-row"]:not([data-state="checking"])');
  await d.pointerAway();
  await sweep("récents", SHELL_ROOT, "panel");
  await d.escape();
  await d.waitFor("récents fermés", absent, '[data-testid="recent-panel"]');
  await d.click(MENU(3));
  await d.waitFor("menu Analyse", exists, ".titlebar-menus .menu-list");
  await d.pointerAway();
  await sweep("menu:analyse", SHELL_ROOT, "menu");
  await d.escape();
  await d.waitFor("menu fermé", absent, ".titlebar-menus .menu-list");
  await d.click(MENU(4));
  await d.waitFor("menu Aide", exists, ".titlebar-menus .menu-list");
  await d.pointerAway();
  await sweep("menu:aide", SHELL_ROOT, "menu");
  await d.escape();
  for (const [entry, dialog] of [
    [1, "shortcuts-dialog"],
    [2, "export-dialog"],
    [3, "about-dialog"],
  ] as const) {
    await d.click(MENU(4));
    await d.click(`.titlebar-menus .menu:nth-child(4) .menu-list > :nth-child(${entry})`);
    const root = `[data-testid="${dialog}"]`;
    await d.waitFor(`dialogue ${dialog}`, exists, root);
    await d.pointerAway();
    await sweep(`aide:${dialog}`, root, "dialog");
    await d.escape();
    await d.waitFor(`dialogue ${dialog} fermé`, absent, root);
  }
}

/** Éléments interactifs et clés de données visibles de `root` (compris) sans infobulle non vide (`data-tip`). */
export function untipped(root: string): string[] {
  const scope = document.querySelector(root);
  if (scope === null) return [`${root} absent`];
  const interactive =
    'button, input, select, textarea, a[href], [role="tab"], [role="separator"], [role="slider"], [role="radio"], [role="checkbox"], [role="switch"], [role="menuitem"], [role="treeitem"], [role="row"][aria-selected], [tabindex]:not([tabindex="-1"])';
  // Clés des données : lignes clé / valeur, en-têtes de colonnes (cellules d'en-tête, ou libellés
  // d'une ligne d'en-tête décorative : arbre de structure, volets de la Syntaxe).
  const keys = '[data-testid="kv-key"], th, [role="columnheader"], .st-cols > *, .sx-cols > *';
  const out: string[] = [];
  const all = `${interactive}, ${keys}`;
  // La racine comprise (message de dépôt : un bouton).
  for (const el of [scope, ...scope.querySelectorAll(all)]) {
    if (!el.matches(all) || !el.checkVisibility({ visibilityProperty: true })) continue;
    // Infobulle de l'élément, ou de son libellé (champ dans un `label`) ou de son groupe (boutons
    // radio) : elle s'ouvre au focus de l'élément (`onFocusCapture`) comme au survol.
    const holder = el.hasAttribute("data-tip") ? el : el.closest('label[data-tip], [role="radiogroup"][data-tip]');
    if ((holder?.getAttribute("data-tip") ?? "").trim() !== "") continue;
    out.push(`${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} ${el.outerHTML.slice(0, 120)}`);
  }
  return out;
}

/** Élément focalisé : marque posée par `tabbables` (vide si posé depuis), zone, contour. */
export interface Focused {
  mark: string;
  label: string;
  area: string;
  outline: string;
}

/** Élément actif, sa zone de l'écran et le style de son contour. */
export function focused(): Focused | null {
  const el = document.activeElement as HTMLElement | null;
  if (el === null || el === document.body) return null;
  const s = getComputedStyle(el);
  const area = el.closest("nav")
    ? "menus"
    : el.closest(".titlebar [role='toolbar']") !== null
      ? "toolbar"
      : (el.closest("[data-testid]")?.getAttribute("data-testid") ?? el.tagName);
  return {
    mark: el.dataset["sweep"] ?? "",
    label: el.outerHTML.slice(0, 100),
    area,
    outline: `${s.outlineStyle} ${s.outlineWidth} ${s.outlineColor}`,
  };
}

/**
 * Éléments de `root` atteignables à la tabulation (visibles, actifs, `tabIndex` ≥ 0, hors d'un
 * sous-arbre inerte ; un seul arrêt par groupe de boutons radio natifs), marqués d'un numéro
 * (`data-sweep`) et rendus par numéro.
 */
export function tabbables(root: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const el of document.querySelectorAll<HTMLElement>("[data-sweep]")) delete el.dataset["sweep"];
  const scope = document.querySelector(root);
  if (scope === null) return out;
  let i = 0;
  for (const el of scope.querySelectorAll<HTMLElement>("*")) {
    if (el.tabIndex < 0 || (el as HTMLButtonElement).disabled === true || el.closest("[inert]") !== null) continue;
    if (!el.checkVisibility({ visibilityProperty: true })) continue;
    if (el instanceof HTMLInputElement && el.type === "radio" && el.name !== "" && !el.checked) {
      const group = scope.querySelectorAll<HTMLInputElement>(`input[type="radio"][name="${el.name}"]`);
      if ([...group].some((r) => r.checked) || group[0] !== el) continue;
    }
    i += 1;
    el.dataset["sweep"] = String(i);
    out[String(i)] = `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} ${el.outerHTML.slice(0, 100)}`;
  }
  return out;
}

/** Contour attendu d'un élément focalisé : trait plein de 2 px à la couleur calculée de `--focus`. */
export function focusRing(): string {
  const probe = document.createElement("span");
  probe.style.color = "var(--focus)";
  document.body.append(probe);
  const c = getComputedStyle(probe).color;
  probe.remove();
  return `solid 2px ${c}`;
}

/** Focus retiré (départ de la tabulation du haut du document). */
export function blurActive(): null {
  (document.activeElement as HTMLElement | null)?.blur();
  return null;
}

/** Résultat d'un tour de tabulation. */
export interface TabRound {
  /** Éléments atteignables jamais atteints. */
  unseen: string[];
  /** Éléments atteints sans le contour du focus. */
  invisible: string[];
  /** Zones atteintes. */
  areas: string[];
}

/**
 * Tour de tabulation de `root` dans l'état `state` : du haut du document, Tab jusqu'au retour au
 * premier arrêt ; chaque élément atteignable doit être atteint avec le contour `ring`.
 */
export async function tabRound(d: SweepDriver, root: string, state: string, ring: string): Promise<TabRound> {
  const expected = await d.run(tabbables, root);
  await d.run(blurActive, "");
  const reached = new Set<string>();
  const invisible: string[] = [];
  const areas = new Set<string>();
  let first: string | null = null;
  for (let i = 0; i < MAX_TAB_STOPS; i += 1) {
    await d.tab();
    const f = await d.run(focused, "");
    if (f === null) continue;
    const key = f.mark === "" ? f.label : f.mark;
    if (key === first) break;
    first ??= key;
    reached.add(f.mark);
    areas.add(f.area);
    if (f.outline !== ring) invisible.push(`${state} · ${f.area} ${f.label} : ${f.outline}`);
  }
  const unseen = Object.entries(expected)
    .filter(([mark]) => !reached.has(mark))
    .map(([, label]) => `${state} · ${label}`);
  return { unseen, invisible, areas: [...areas] };
}

/** Défauts de la pseudo-langue : textes visibles non pseudo-localisés, conteneurs qui débordent. */
export interface PseudoDefects {
  untransformed: string[];
  overflowing: string[];
}

/**
 * Défauts de `root` : textes visibles non pseudo-localisés (encadrés de ⟦…⟧), sauf les données
 * (nombres, unités de mesure, PID) et les éléments marqués non traduisibles (`translate="no"`) ;
 * conteneurs de texte qui débordent de leur boîte (sans défilement ni points de suspension).
 */
export function pseudoDefects(root: string): PseudoDefects {
  const scope = document.querySelector(root);
  if (scope === null) return { untransformed: [`${root} absent`], overflowing: [] };
  const where = (el: Element): string =>
    `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} <${el.tagName.toLowerCase()} class="${el.getAttribute("class") ?? ""}">`;
  // Données : PID et nombres en hexadécimal, nombres et durées avec leur unité de mesure (formats
  // de `i18n/format.ts`, I18N.FORMAT.01).
  const data = [/0x[0-9a-f]+/giu, /\d[\d\s\u00a0\u202f.,:]*\s?(?:[KMGT]?o|[kMG]?bit\/s|[nµm]?s)?(?!\p{L})/gu];
  // Hauteur tolérée au-delà de la boîte (interligne d'un badge), en deçà d'une ligne repliée.
  const LINE_SLACK = 4;
  const untransformed: string[] = [];
  const overflowing = new Set<string>();
  const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
    const text = (n.textContent ?? "").trim();
    const el = n.parentElement;
    if (text === "" || el === null || !el.checkVisibility({ visibilityProperty: true })) continue;
    const rest = data.reduce((s, re) => s.replace(re, ""), text);
    if (!/[⟦⟧]/u.test(text) && el.closest('[translate="no"]') === null && /\p{L}/u.test(rest)) {
      untransformed.push(`${where(el)} : ${text}`);
    }
    // Conteneur du texte : premier ancêtre qui n'est pas en ligne (une boîte en ligne n'a pas de
    // largeur propre). Il déborde si son contenu dépasse sa boîte, sauf s'il défile (débordement
    // voulu) ou s'il coupe sa ligne par des points de suspension (texte entier dans l'infobulle).
    let box: HTMLElement | null = el;
    while (box !== null && getComputedStyle(box).display === "inline") box = box.parentElement;
    // Texte réservé aux lecteurs d'écran (boîte de 1 px découpée) : jamais affiché.
    if (box === null || (box.clientWidth <= 1 && box.clientHeight <= 1)) continue;
    const s = getComputedStyle(box);
    const scrollsX = s.overflowX === "auto" || s.overflowX === "scroll";
    const scrollsY = s.overflowY === "auto" || s.overflowY === "scroll";
    const ellipsis = s.textOverflow === "ellipsis";
    if (!scrollsX && !ellipsis && box.scrollWidth > box.clientWidth + 1) {
      overflowing.add(`${where(box)} largeur ${box.scrollWidth} > ${box.clientWidth} : ${text}`);
    }
    // Hauteur : une ligne de plus que la boîte (texte replié).
    if (!scrollsY && box.scrollHeight > box.clientHeight + LINE_SLACK) {
      overflowing.add(`${where(box)} hauteur ${box.scrollHeight} > ${box.clientHeight} : ${text}`);
    }
  }
  return { untransformed, overflowing: [...overflowing] };
}

/**
 * Recouvrement de la barre d'état par le message de dépôt (px de hauteur, 0 sans recouvrement) ;
 * `null` si l'un des deux n'est pas affiché.
 */
export function noticeOverlap(): number | null {
  const notice = document.querySelector('[data-testid="drop-notice"]')?.getBoundingClientRect();
  const bar = document.querySelector('[data-testid="statusbar"]')?.getBoundingClientRect();
  if (notice === undefined || bar === undefined) return null;
  const x = Math.min(notice.right, bar.right) - Math.max(notice.left, bar.left);
  const y = Math.min(notice.bottom, bar.bottom) - Math.max(notice.top, bar.top);
  return x > 0 && y > 0 ? Math.round(y) : 0;
}

/**
 * Valeurs du panneau Données (`root`) coupées : texte visible plus large que sa boîte (points de
 * suspension), avec le texte entier.
 * 2026-12-20, décision du porteur (retour sur la page de comparaison) : une clé longue reste sur une
 * ligne avec une ellipse (son infobulle reste) ; seules les valeurs doivent rester entières.
 * Ancien texte : « Clés et valeurs du panneau Données coupées » (sélecteur `.kv-key, .kv-text`).
 */
export function clippedData(root: string): string[] {
  const scope = document.querySelector(root);
  if (scope === null) return [`${root} absent`];
  const out: string[] = [];
  for (const el of scope.querySelectorAll<HTMLElement>(".kv-text")) {
    if (!el.checkVisibility({ visibilityProperty: true })) continue;
    if (el.scrollWidth > el.clientWidth + 1) {
      const key = el.closest('[data-testid="kv"]')?.getAttribute("data-key") ?? "?";
      out.push(`${key} ${el.className} ${el.scrollWidth} > ${el.clientWidth} : ${(el.textContent ?? "").trim()}`);
    }
  }
  return out;
}
