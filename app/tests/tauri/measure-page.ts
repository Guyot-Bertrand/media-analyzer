// Fonctions de page des bancs de la Tâche 14 de M7 (fenêtre Tauri seulement : `test_drop` passe par
// `__TAURI_INTERNALS__.invoke`). Comme celles de `../bridge/measure.ts`, chacune est envoyée à la
// page par sérialisation (`browser.execute`) : elle est autonome, ne lit rien du module et prend un
// seul argument. Les durées sont prises dans la page (`performance.now`), jusqu'à l'image peinte
// suivante (`requestAnimationFrame`).

/** Ouverture d'un fichier déposé jusqu'à sa 1re image peinte. */
export interface OpenFirst {
  /** Du dépôt (`test_drop`) à l'image 0 du fichier peinte (ms). */
  ms: number;
  /** Du dépôt au chemin du fichier dans la barre de titre (ms). */
  titleMs: number;
}

/**
 * Dépose `path` (`test_drop`) et attend, au plus `timeoutMs`, son chemin dans la barre de titre et
 * son image 0 dans la vue Vidéo (`data-pres`), puis l'image peinte suivante. L'image affichée avant
 * le dépôt ne doit pas être l'image 0 d'un autre fichier (le banc déplace l'ancien fichier avant).
 */
export async function pageOpenFirst(arg: { path: string; timeoutMs: number }): Promise<OpenFirst> {
  const title = (): string | null => {
    const name = document.querySelector(".titlebar-file-name");
    if (name === null) return null;
    return `${document.querySelector(".titlebar-file-dir")?.textContent ?? ""}${name.textContent ?? ""}`;
  };
  const pres = (): string | null | undefined => document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres");
  const frame = (): Promise<number> =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`aucune image peinte en 10 s (visibilité : ${document.visibilityState})`)), 10_000);
      requestAnimationFrame(() => {
        clearTimeout(timer);
        resolve(performance.now());
      });
    });
  const w = window as unknown as { __TAURI_INTERNALS__: { invoke(cmd: string, args: Record<string, unknown>): Promise<unknown> } };
  let titleAt: number | null = null;
  const t0 = performance.now();
  await w.__TAURI_INTERNALS__.invoke("test_drop", { paths: [arg.path] });
  await new Promise<void>((resolve, reject) => {
    const check = (): boolean => {
      if (titleAt === null && title() === arg.path) titleAt = performance.now();
      return titleAt !== null && pres() === "0";
    };
    if (check()) {
      resolve();
      return;
    }
    const obs = new MutationObserver(() => {
      if (!check()) return;
      obs.disconnect();
      clearTimeout(timer);
      resolve();
    });
    obs.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["data-pres"] });
    const timer = setTimeout(() => {
      obs.disconnect();
      reject(new Error(`${arg.path} : image 0 non affichée en ${arg.timeoutMs} ms (titre : ${title()}, vue : ${pres()})`));
    }, arg.timeoutMs);
  });
  const painted = await frame();
  return { ms: painted - t0, titleMs: (titleAt ?? painted) - t0 };
}

/**
 * Indicateur propre à un saut en attente de l'index (PERF.OPEN.01, 2e critère) : élément que
 * l'interface devra poser (`data-testid="goto-pending"`) tant qu'un saut « Aller à » vers une image
 * pas encore indexée attend, avec l'image demandée dans `data-target`. Il n'existe pas aujourd'hui
 * (l'interface refuse le saut, `goto-not-indexed`) : le critère reste en échec jusqu'à la Tâche 17.
 * L'indication générale de l'indexation (`status-index` à `running`) ne compte pas : elle est
 * toujours affichée pendant cet essai.
 */
export const GOTO_PENDING = "goto-pending";

/** Saut au-delà de la partie indexée (PERF.OPEN.01, 2e critère). */
export interface JumpBeyond {
  /** État de l'index (`status-index`) au moment du saut ; l'essai ne vaut que s'il est `running`. */
  indexState: string | null;
  /** Message affiché sous la barre des vignettes (`nav-notice`) : refus du saut. */
  notice: string | null;
  /** Du saut à l'image demandée peinte (ms), `null` si elle n'est pas venue. */
  shownMs: number | null;
  /**
   * Indicateur du saut en attente (`goto-pending`, `data-target` égal à l'image demandée) vu avant
   * l'image.
   */
  pendingShown: boolean;
  /**
   * Diagnostic (Tâche 0b de M8c) : champ en lecture seule à l'Entrée, étapes du saut notées par
   * l'interface (`gotoTrace`) et appels `goto_frame` relevés depuis l'Entrée (instrumentation du
   * banc, `__maBenchCalls`, si elle est posée).
   */
  diag?: { readOnly: boolean; trace: unknown[]; gotoCalls: { t0: number; t1: number; request: unknown }[] };
}

/**
 * « Aller à » `to` pendant l'indexation, puis attente, au plus `timeoutMs`, d'un refus (`nav-notice`)
 * ou de l'image `to` peinte. Le critère demande une attente signalée jusqu'à la fin de
 * l'indexation, puis l'image : un refus, une image absente ou une attente sans son indicateur
 * (`GOTO_PENDING`) sont des échecs (voir `jumpBeyondFailed`).
 */
export async function pageJumpBeyond(arg: { to: number; timeoutMs: number; pending: string }): Promise<JumpBeyond> {
  const indexState = (): string | null => document.querySelector('[data-testid="status-index"]')?.getAttribute("data-state") ?? null;
  const notice = (): string | null => document.querySelector('[data-testid="nav-notice"]')?.textContent ?? null;
  const pres = (): string | null | undefined => document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres");
  const pending = (): boolean => document.querySelector(`[data-testid="${arg.pending}"]`)?.getAttribute("data-target") === String(arg.to);
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  const input = document.querySelector<HTMLInputElement>('[data-testid="goto-input"]');
  if (input === null) throw new Error("champ « Aller à » absent");
  const atJump = indexState();
  let pendingShown = false;
  const w = window as unknown as { __maGotoTrace?: unknown[]; __maBenchCalls?: { m: string; t0: number; t1: number; request: unknown }[] };
  w.__maGotoTrace = [];
  const readOnly = input.readOnly;
  const t0 = performance.now();
  const diag = (): NonNullable<JumpBeyond["diag"]> => {
    const trace = w.__maGotoTrace ?? [];
    delete w.__maGotoTrace;
    const gotoCalls = (w.__maBenchCalls ?? [])
      .filter((c) => c.m === "goto_frame" && c.t0 >= t0 - 1)
      .map((c) => ({ t0: Math.round(c.t0 - t0), t1: Math.round(c.t1 - t0), request: c.request }));
    return { readOnly, trace: trace.map((e) => ({ ...(e as object), t: Math.round((e as { t: number }).t - t0) })), gotoCalls };
  };
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, String(arg.to));
  // Comme une frappe : sans `input`, l'interface ignore la saisie et un rendu remet l'image courante
  // dans le champ (image 0 demandée au lieu de `to`, vu une fois dans la campagne de M8f).
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true, cancelable: true }));
  for (;;) {
    const refused = notice();
    if (refused !== null) return { indexState: atJump, notice: refused, shownMs: null, pendingShown, diag: diag() };
    if (pres() === String(arg.to)) {
      const painted = await new Promise<number>((r) => requestAnimationFrame(() => r(performance.now())));
      return { indexState: atJump, notice: null, shownMs: painted - t0, pendingShown, diag: diag() };
    }
    if (pending()) pendingShown = true;
    if (performance.now() - t0 > arg.timeoutMs) return { indexState: atJump, notice: null, shownMs: null, pendingShown, diag: diag() };
    await sleep(5);
  }
}

/** Échec du saut au-delà de l'index : refus, image absente, ou attente sans son indicateur. */
export function jumpBeyondFailed(j: JumpBeyond): boolean {
  return j.notice !== null || j.shownMs === null || !j.pendingShown;
}

/** Une réponse à un pas pendant les tâches de fond (PERF.JOB.01, 1er critère). */
export interface Response {
  /** Du pas (flèche droite) au champ « Aller à » qui montre l'image demandée, peint (ms). */
  ms: number;
  /** Tâche en cours au pas : `indexing` (index en cours), `analysis` (analyses en cours), `idle`. */
  phase: "indexing" | "analysis" | "idle";
  /** Attente de la cible du pas avant le pas, hors mesure (ms). */
  gateMs: number;
}

/**
 * Pas suivants, un toutes les `paceMs` au plus, tant que l'indexation ou les analyses tournent (au
 * plus `count` ; fin après `idleMs` sans tâche). Chaque réponse est mesurée jusqu'au champ « Aller à » mis à jour (image courante
 * de l'interface) et peint, hors attente de l'image elle-même ; l'image est ensuite attendue, hors
 * mesure, avant le pas suivant.
 */
export async function pageRespond(arg: { count: number; paceMs: number; timeoutMs: number; idleMs: number }): Promise<Response[]> {
  const out: Response[] = [];
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  const phase = (): Response["phase"] => {
    if (document.querySelector('[data-testid="status-index"]')?.getAttribute("data-state") === "running") return "indexing";
    if (document.querySelector('[data-testid="report-view"]')?.getAttribute("data-running") === "true") return "analysis";
    return "idle";
  };
  const input = (): HTMLInputElement => {
    const i = document.querySelector<HTMLInputElement>('[data-testid="goto-input"]');
    if (i === null) throw new Error("champ « Aller à » absent");
    return i;
  };
  const pres = (): string | null | undefined => document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres");
  for (let i = 0; i < arg.count; i++) {
    // Fin des tâches : `idleMs` sans aucune (l'analyse peut partir juste après l'index).
    let t = phase();
    const idleSince = performance.now();
    while (t === "idle" && performance.now() - idleSince < arg.idleMs) {
      await sleep(50);
      t = phase();
    }
    if (t === "idle") break;
    const start = performance.now();
    for (;;) {
      const next = document.querySelector('[data-testid="nav-next"]');
      if (next !== null && next.getAttribute("aria-disabled") !== "true") break;
      if (performance.now() - start > arg.timeoutMs) throw new Error(`cible du pas inconnue après ${arg.timeoutMs} ms`);
      await sleep(1);
    }
    const gateMs = performance.now() - start;
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    const expected = String(Number(input().value) + 1);
    const t0 = performance.now();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", code: "ArrowRight", bubbles: true, cancelable: true }));
    while (input().value !== expected) {
      if (performance.now() - t0 > arg.timeoutMs) throw new Error(`pas vers ${expected} sans réponse en ${arg.timeoutMs} ms`);
      await sleep(0);
    }
    const painted = await new Promise<number>((r) => requestAnimationFrame(() => r(performance.now())));
    out.push({ ms: painted - t0, phase: t, gateMs });
    while (pres() !== expected) {
      if (performance.now() - t0 > arg.timeoutMs) throw new Error(`image ${expected} non affichée en ${arg.timeoutMs} ms`);
      await sleep(5);
    }
    const wait = arg.paceMs - (performance.now() - t0);
    if (wait > 0) await sleep(wait);
  }
  return out;
}

/** Annulation de l'analyse de transport (PERF.JOB.01, 2e critère). */
export interface Cancel {
  /** Du clic sur « Interrompre » à l'état `cancelled` affiché (`tr-state`), peint (ms). */
  ms: number;
  /** Lignes d'indicateurs affichées après l'annulation (résultats partiels). */
  rows: number;
  /** Erreur d'action affichée dans la vue de transport après l'annulation (`tr-action-error`). */
  alert: string | null;
}

/**
 * Clic sur « Interrompre » (analyse en cours) ; attente, au plus `timeoutMs`, de l'état
 * `cancelled` ; puis, 500 ms plus tard, lignes et erreur de la vue de transport.
 */
export async function pageCancel(arg: { timeoutMs: number }): Promise<Cancel> {
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  const run = (): string | null => document.querySelector('[data-testid="tr-state"]')?.getAttribute("data-run") ?? null;
  const stop = document.querySelector<HTMLButtonElement>('[data-testid="tr-stop"]');
  if (stop === null || stop.disabled) throw new Error(`bouton « Interrompre » absent ou inactif (état : ${run()})`);
  const t0 = performance.now();
  stop.click();
  while (run() !== "cancelled") {
    if (performance.now() - t0 > arg.timeoutMs) throw new Error(`analyse non interrompue en ${arg.timeoutMs} ms (état : ${run()})`);
    await sleep(1);
  }
  const painted = await new Promise<number>((r) => requestAnimationFrame(() => r(performance.now())));
  await sleep(500);
  return {
    ms: painted - t0,
    rows: document.querySelectorAll('[data-testid="tr-row"]').length,
    alert: document.querySelector('[data-testid="tr-action-error"]')?.textContent ?? null,
  };
}

/** Relevé des octets des réponses `frame://` (`size` des appels de `calls.ts`), marche ou arrêt. */
export function pageSizes(on: boolean): boolean {
  (window as unknown as { __maBenchSizes?: boolean }).__maBenchSizes = on;
  return on;
}

/** Texte de la page contient l'un des `texts` (message d'erreur de lecture, en français ou en anglais). */
export function pageHasText(texts: string[]): string | null {
  const body = document.body.innerText;
  return texts.find((t) => body.includes(t)) ?? null;
}
