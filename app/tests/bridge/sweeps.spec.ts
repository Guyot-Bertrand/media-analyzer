// Balayages de l'écran principal sur le pont (vrai moteur, corpus généré) : sur `tr_cc`, aucun
// texte français en anglais, infobulle sur chaque élément interactif et chaque clé de donnée,
// tabulation sur tout l'écran avec un focus visible ; sur `syn_ts_sps_reserved` (un message rattaché
// à une image, que le rapport marque), synchronisation de toutes les vues sur l'image courante
// quelle que soit la vue qui la change (vignettes, rapport, débits, « Aller à »). La pseudo-langue
// a son propre fichier (`pseudo.spec.ts`) : elle n'existe que dans la construction `dist-mock`.
//
// Les balayages parcourent les quatre onglets de la vue centrale et les deux rubriques du panneau
// Données, en 1920 × 1080 (tous les panneaux ouverts). Un défaut trouvé est corrigé dans le
// composant concerné, jamais exempté ici. Analyses lancées dès la fin de l'indexation
// (`analysis.launch = "always"` : TR 101 290 et débits).
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";
import { CENTRAL_TABS, DATA_TABS, analysed, eachState } from "./sweep";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n' });

test.use({ viewport: { width: 1920, height: 1080 } });

/** Lettres accentuées et guillemets propres au français. */
const FRENCH_MARKS = /[àâçéèêëîïôöûùüÿœæ«»]/iu;
/** Mots français de l'interface (aucun n'est un mot anglais). */
const FRENCH_WORDS =
  /\b(?:Fichier|Ouvrir|Réglages|Rapport|Données|Débits?|Vidéo|Syntaxe|erreurs?|avertissements?|Aller|précédente|suivante|Moteur|connecté|Indexation|terminée|Flux|paquets?|octets|Toutes|seules|Regrouper|Famille|Exporter|Aide|Outils|Affichage|Journal|Décodage|matériel|logiciel|Aucune?|bientôt|Lancer|Relancer|Interrompre|Fenêtre|Moyen(?:ne)?|Durée|Taille|images?)\b/iu;

/**
 * Textes visibles de l'écran principal et textes portés par ses éléments (infobulles, noms
 * accessibles, indications de saisie), avec l'élément qui les porte.
 */
function shownTexts(page: Page): Promise<{ where: string; text: string }[]> {
  return page.getByTestId("shell").evaluate((shell) => {
    const out: { where: string; text: string }[] = [];
    const where = (el: Element): string =>
      `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} <${el.tagName.toLowerCase()} class="${el.getAttribute("class") ?? ""}">`;
    const walker = document.createTreeWalker(shell, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      const text = (n.textContent ?? "").trim();
      const el = n.parentElement;
      if (text === "" || el === null || !el.checkVisibility({ visibilityProperty: true })) continue;
      out.push({ where: where(el), text });
    }
    for (const el of shell.querySelectorAll("[data-tip], [aria-label], [title], [placeholder], [aria-valuetext]")) {
      for (const a of ["data-tip", "aria-label", "title", "placeholder", "aria-valuetext"]) {
        const v = el.getAttribute(a);
        if (v !== null && v.trim() !== "") out.push({ where: `${where(el)} @${a}`, text: v });
      }
    }
    return out;
  });
}

test.describe("english system language", () => {
  // Langue du système anglaise (réglage `ui.language = "system"` par défaut).
  test.use({ locale: "en-US" });

  test("english main screen shows no french text", async ({ app }) => {
    covers("I18N.LANG.01");
    const { page } = app;
    await analysed(app, "tr_cc.ts");
    await expect(page.locator("#tab-video")).toHaveText("Video");
    const found: string[] = [];
    await eachState(page, async (state) => {
      for (const { where, text } of await shownTexts(page)) {
        if (FRENCH_MARKS.test(text) || FRENCH_WORDS.test(text)) found.push(`${state} · ${where} : ${text}`);
      }
    });
    expect([...new Set(found)]).toEqual([]);
  });
});

/** Éléments interactifs et clés de données visibles sans infobulle non vide (`data-tip`). */
function untipped(page: Page): Promise<string[]> {
  return page.getByTestId("shell").evaluate((shell) => {
    const interactive =
      'button, input, select, textarea, a[href], [role="tab"], [role="separator"], [role="slider"], [role="radio"], [role="checkbox"], [role="switch"], [role="menuitem"], [role="treeitem"], [tabindex]:not([tabindex="-1"])';
    // Clés des données : lignes clé / valeur, en-têtes de colonnes.
    const keys = '[data-testid="kv-key"], th, [role="columnheader"]';
    const out: string[] = [];
    for (const el of shell.querySelectorAll(`${interactive}, ${keys}`)) {
      if (!el.checkVisibility({ visibilityProperty: true })) continue;
      // Infobulle de l'élément, ou de son libellé (champ dans un `label`) ou de son groupe (boutons
      // radio) : elle s'ouvre au focus de l'élément (`onFocusCapture`) comme au survol.
      const holder = el.hasAttribute("data-tip") ? el : el.closest('label[data-tip], [role="radiogroup"][data-tip]');
      if ((holder?.getAttribute("data-tip") ?? "").trim() !== "") continue;
      out.push(`${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} ${el.outerHTML.slice(0, 120)}`);
    }
    return out;
  });
}

test("every interactive element and data key of the main screen has a tooltip", async ({ app }) => {
  covers("UI.TOOLTIP.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  const missing: string[] = [];
  let swept = 0;
  await eachState(page, async (state) => {
    swept += 1;
    for (const m of await untipped(page)) missing.push(`${state} · ${m}`);
  });
  expect(swept).toBe(CENTRAL_TABS.length * DATA_TABS.length);
  expect([...new Set(missing)]).toEqual([]);
  // L'infobulle portée s'affiche bien au focus : une clé de donnée et un bouton de la vue.
  const tooltip = page.getByRole("tooltip");
  for (const el of [page.getByTestId("kv-value").first(), page.getByTestId("toolbar-open")]) {
    await el.focus();
    await expect(tooltip).toBeVisible();
    expect(((await tooltip.textContent()) ?? "").trim()).not.toBe("");
    await el.blur();
    await expect(tooltip).toHaveCount(0);
  }
});

/** Élément focalisé : marque posée par `tabbables` (vide si posé depuis), zone, contour. */
interface Focused {
  mark: string;
  label: string;
  area: string;
  outline: string;
}

/** Élément actif, sa zone de l'écran et le style de son contour. */
function focused(page: Page): Promise<Focused | null> {
  return page.evaluate(() => {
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
  });
}

/**
 * Éléments atteignables à la tabulation (visibles, actifs, `tabIndex` ≥ 0 ; un seul arrêt par
 * groupe de boutons radio natifs), marqués d'un numéro (`data-sweep`) et rendus par numéro.
 */
function tabbables(page: Page): Promise<Record<string, string>> {
  return page.getByTestId("shell").evaluate((shell) => {
    const out: Record<string, string> = {};
    let i = 0;
    for (const el of shell.querySelectorAll<HTMLElement>("*")) {
      delete el.dataset["sweep"];
      if (el.tabIndex < 0 || (el as HTMLButtonElement).disabled === true || el.closest("[inert]") !== null) continue;
      if (!el.checkVisibility({ visibilityProperty: true })) continue;
      if (el instanceof HTMLInputElement && el.type === "radio" && el.name !== "" && !el.checked) {
        const group = shell.querySelectorAll<HTMLInputElement>(`input[type="radio"][name="${el.name}"]`);
        if ([...group].some((r) => r.checked) || group[0] !== el) continue;
      }
      i += 1;
      el.dataset["sweep"] = String(i);
      out[String(i)] = `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} ${el.outerHTML.slice(0, 100)}`;
    }
    return out;
  });
}

/** Couleur calculée de `--focus`. */
function focusColour(page: Page): Promise<string> {
  return page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.color = "var(--focus)";
    document.body.append(probe);
    const c = getComputedStyle(probe).color;
    probe.remove();
    return c;
  });
}

/** Garde : nombre maximal d'arrêts de tabulation parcourus pour un état de l'écran. */
const MAX_TAB_STOPS = 400;

test("tab order covers the whole main screen with a visible focus", async ({ app }) => {
  covers("UI.A11Y.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  const ring = `solid 2px ${await focusColour(page)}`;
  const unseen: string[] = [];
  const invisible: string[] = [];
  const areas = new Set<string>();
  await eachState(page, async (state) => {
    const expected = await tabbables(page);
    // Départ du haut du document : focus retiré, puis Tab jusqu'au retour au premier arrêt.
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    const reached = new Set<string>();
    let first: string | null = null;
    for (let i = 0; i < MAX_TAB_STOPS; i += 1) {
      await page.keyboard.press("Tab");
      const f = await focused(page);
      if (f === null) continue;
      const key = f.mark === "" ? f.label : f.mark;
      if (key === first) break;
      first ??= key;
      reached.add(f.mark);
      areas.add(f.area);
      if (f.outline !== ring) invisible.push(`${state} · ${f.area} ${f.label} : ${f.outline}`);
    }
    for (const [mark, label] of Object.entries(expected)) if (!reached.has(mark)) unseen.push(`${state} · ${label}`);
  });
  expect([...new Set(unseen)]).toEqual([]);
  expect([...new Set(invisible)]).toEqual([]);
  for (const area of ["menus", "toolbar", "panel-structure", "view", "panel-data", "thumbnails", "panel-report", "statusbar"]) {
    expect([...areas], area).toContain(area);
  }
});

/**
 * Toutes les vues présentes sur l'image `pres` : vignettes, barre de position, panneau Données,
 * rapport (`data-current` sur les seuls messages de l'image), vue Vidéo, puis vue Syntaxe ; rend
 * l'écran sur la vue Vidéo.
 */
async function everyViewAt(page: Page, pres: number): Promise<void> {
  const n = String(pres);
  await expect(page.locator(`[data-testid="thumb"][data-pres="${n}"]`)).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", n);
  await expect(page.getByTestId("data-panel").locator('[data-testid="kv"][data-key="data-pres"]').getByTestId("kv-text")).toHaveText(n);
  // Le message de syntaxe est celui de l'image 0 : marqué sur elle seule.
  if (pres === SPS_FRAME) await expect(spsRow(page)).toHaveAttribute("data-current", "true");
  else await expect(spsRow(page)).not.toHaveAttribute("data-current");
  await expect(page.locator('[data-testid="report-row"][data-current="true"]')).toHaveCount(pres === SPS_FRAME ? 1 : 0);
  await page.locator("#tab-video").click();
  await expect(page.getByTestId("video-info")).toContainText(`Prés. ${n}`);
  await page.locator("#tab-syntax").click();
  await expect(page.getByTestId("syntax-sub-au")).toContainText(`Image ${n} (`);
  await page.locator("#tab-video").click();
}

/**
 * `syn_ts_sps_reserved` (manifeste) : 250 images, GOP de 25 ; le SPS de l'image 0 (position 564)
 * a `reserved_zero_2bits` à 3, que le contrôle de syntaxe (lancé à l'indexation) rattache à cette
 * image. Les messages TR 101 290 et de transport ne sont situés que par leur position : le rapport
 * ne les marque pas sur l'image courante (`report_of_frame`, voir docs/12-revue-m6a.md).
 */
const SPS_FRAME = 0;
const spsRow = (page: Page): Locator =>
  page.getByTestId("report-row").filter({ hasText: "reserved_zero_2bits vaut 3 au lieu de 0" });

test("thumbnails report bitrate and goto move every view to the same frame", async ({ app }) => {
  covers("UI.SYNC.01");
  const { page } = app;
  await analysed(app, "syn_ts_sps_reserved.ts");
  // Rapport à plat, messages de syntaxe seuls (le message de l'image 0 toujours rendu).
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-family").selectOption("syntax");
  await expect(spsRow(page)).toHaveCount(1);
  await everyViewAt(page, 0);
  // Vignettes : clic sur l'image 3.
  await page.locator('[data-testid="thumb"][data-pres="3"]').click();
  await everyViewAt(page, 3);
  // Débits : clic à 50 % de la durée du graphe, image médiane (125).
  await page.locator("#tab-bitrate").click();
  await expect(page.getByTestId("br-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  await expect(page.getByTestId("br-plot")).toHaveAttribute("data-ready", "true");
  const over = page.locator('[data-testid="br-plot"] .u-over');
  const box = await over.boundingBox();
  if (box === null) throw new Error("zone tracée absente");
  await over.click({ position: { x: box.width / 2, y: box.height / 2 } });
  await everyViewAt(page, 125);
  // « Aller à » 200.
  const input = page.getByTestId("goto-input");
  await input.fill("200");
  await input.press("Enter");
  await everyViewAt(page, 200);
  // Rapport : double-clic sur le message du SPS, image 0.
  await spsRow(page).dblclick();
  await everyViewAt(page, SPS_FRAME);
});
