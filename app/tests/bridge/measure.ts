// Banc de mesure de l'interface réelle (M6b, Tâche 13), commun à la fenêtre Tauri
// (`tests/tauri/measure.e2e.ts`, WebdriverIO) et au mode navigateur (`tests/bridge/measure.spec.ts`,
// Playwright). Lancé seulement avec `MA_MEASURE=1`, jamais par la CI ; il ne couvre aucune exigence
// (aucun `covers`). Les fonctions `page*` s'exécutent DANS la page : chacune est autonome (sérialisée
// par `browser.execute` ou `page.evaluate`, elle ne lit rien du module) et prend un seul argument.
// Les marques `performance` (`ma-bench:…`) sont posées par ces fonctions, jamais par l'interface
// livrée. Le reste (graine, statistiques, garde de charge) tourne dans Node.
import { cpus, loadavg } from "node:os";

/** Une action de navigation : pas (flèche), saut (« Aller à »), défilement des vignettes. */
export type NavAction =
  | { type: "step"; key: "ArrowRight" | "ArrowLeft"; expect: number; measure: boolean }
  | { type: "jump"; to: number; measure: boolean }
  | { type: "wheel"; frames: number; from: number };

/** Série d'actions jouée dans la page. */
export interface NavPlan {
  label: string;
  actions: NavAction[];
  /** Intervalle minimal entre deux débuts d'action mesurée (ms), 0 : enchaînées. */
  paceMs: number;
  /** Attente maximale d'une image (ms) ; au-delà, l'action est comptée en échec. */
  timeoutMs: number;
  /** Modulo du numéro incrusté (`code_modulo` du manifeste du corpus). */
  modulo: number;
  /** Contrôle du numéro incrusté (faux quand la bande n'est pas dans la région visible). */
  check?: boolean;
  /**
   * Après la dernière action, attente des vignettes de la position finale toutes dessinées
   * (`thumbsAfterMs`), au plus `timeoutMs` : au-delà, la série échoue.
   */
  thumbsAfter?: boolean;
}

/** Résultat d'une série : durées des actions mesurées (ms), dans l'ordre. */
export interface NavResult {
  label: string;
  /** De l'action à l'animation qui suit l'image affichée (`requestAnimationFrame`). */
  ms: number[];
  /** De l'action au rendu React qui pose l'image (`data-pres` de la vue Vidéo). */
  commitMs: number[];
  /** Images dont le numéro incrusté (pixels du canvas) ne correspond pas. */
  badPixels: number;
  /** Images dont les pixels n'ont pas pu être lus (canvas effacé après présentation). */
  unchecked: number;
  /** Début de chaque action mesurée (`performance.now`), pour la rapprocher des appels relevés. */
  startMs: number[];
  /** Attente, avant chaque pas mesuré et hors de sa durée, des cibles du moteur (voir `targetsKnown`). */
  gateMs: number[];
  /** Durées d'attente des vignettes lointaines (ms), une par défilement. */
  wheelMs: number[];
  /**
   * De l'action à l'arrivée des pixels de l'image (`frame://…/frame_pixels`), quand le banc de la
   * fenêtre relève ses requêtes (`__maBenchCalls`) ; `NaN` sinon.
   */
  bytesMs: number[];
  /**
   * Du début de la dernière action à ses vignettes toutes dessinées (fenêtre de la position finale,
   * aucune image « en cours ») ; `null` sans `thumbsAfter`.
   */
  thumbsAfterMs: number | null;
  /** Vignettes de la position finale en échec (image refusée ou impossible) ; `null` sans `thumbsAfter`. */
  thumbsFailed: number | null;
}

/**
 * Joue `plan` dans la page : chaque action mesurée part d'une marque `ma-bench:<label>:<i>:start`
 * et finit à l'animation qui suit l'image demandée (`performance.measure`). Le numéro incrusté
 * est contrôlé après la mesure, hors de sa durée.
 */
export async function pageNav(plan: NavPlan): Promise<NavResult> {
  const out: NavResult = { label: plan.label, ms: [], commitMs: [], badPixels: 0, unchecked: 0, startMs: [], gateMs: [], wheelMs: [], bytesMs: [], thumbsAfterMs: null, thumbsFailed: null };
  const pres = (): number | null => {
    const v = document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres");
    return v === null || v === undefined ? null : Number(v);
  };
  const code = (): number | null => {
    const c = document.querySelector('[data-testid="video-canvas"]');
    if (!(c instanceof HTMLCanvasElement)) return null;
    const gl = c.getContext("webgl2");
    if (gl === null) return null;
    const w = gl.drawingBufferWidth;
    const h = gl.drawingBufferHeight;
    if (w === 0 || h === 0) return null;
    const row = new Uint8Array(w * 4);
    gl.readPixels(0, h >> 1, w, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
    const tints = new Set<string>();
    for (let i = 0; i < row.length; i += 4) tints.add(`${row[i]},${row[i + 1]},${row[i + 2]}`);
    if (tints.size < 2) return null;
    gl.readPixels(0, h - 1 - Math.floor(h / 48), w, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
    let n = 0;
    for (let i = 0; i < 16; i++) {
      const x = Math.floor(((i + 0.5) * w) / 16);
      if ((row[x * 4] ?? 0) >= 128) n |= 1 << i;
    }
    return n;
  };
  /** Instant de l'image peinte suivante ; sans image après 10 s, la série échoue (jamais d'attente muette). */
  const frame = (): Promise<number> =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`aucune image peinte en 10 s (requestAnimationFrame muet ; visibilité : ${document.visibilityState})`)),
        10_000,
      );
      requestAnimationFrame(() => {
        clearTimeout(timer);
        resolve(performance.now());
      });
    });
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  /** Instant du rendu qui affiche `target`, `null` après `timeout`. */
  const shown = (target: number, timeout: number): Promise<number | null> =>
    new Promise((resolve) => {
      if (pres() === target) {
        resolve(performance.now());
        return;
      }
      const obs = new MutationObserver(() => {
        if (pres() !== target) return;
        obs.disconnect();
        clearTimeout(timer);
        resolve(performance.now());
      });
      obs.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-pres"] });
      const timer = setTimeout(() => {
        obs.disconnect();
        resolve(null);
      }, timeout);
    });
  /**
   * Cible du pas connue : l'interface ignore une flèche tant que `nav_targets` n'a pas répondu pour
   * l'image courante (bouton du même pas inactif) ; sans cette attente, la série perdrait un pas.
   */
  const targetsKnown = async (key: "ArrowRight" | "ArrowLeft"): Promise<number> => {
    const id = key === "ArrowRight" ? "nav-next" : "nav-prev";
    const t0 = performance.now();
    for (;;) {
      const button = document.querySelector(`[data-testid="${id}"]`);
      if (button !== null && button.getAttribute("aria-disabled") !== "true") return performance.now() - t0;
      if (performance.now() - t0 > plan.timeoutMs) throw new Error(`${plan.label} : cible du pas (${id}) inconnue après ${plan.timeoutMs} ms`);
      await sleep(1);
    }
  };
  /** Vignettes de la barre toutes à partir de `from`, et leurs images dessinées (ou refusées). */
  const farThumbsReady = (from: number): boolean => {
    const cards = [...document.querySelectorAll<HTMLElement>('[data-testid="thumb"]')];
    if (cards.length === 0) return false;
    return cards.every((c) => {
      if (Number(c.dataset["pres"]) < from) return false;
      const state = c.querySelector("canvas")?.getAttribute("data-state");
      return state === undefined || state === null || state !== "loading";
    });
  };
  /**
   * Vignettes de la position finale `target` toutes dessinées : la fenêtre est celle de `target`
   * (centrée, ou calée au début du fichier ; après un saut, calée à la fin), et aucune image n'est
   * « en cours ». Rend le nombre de vignettes en échec, `null` tant que ce n'est pas le cas.
   */
  const finalThumbs = (target: number, afterJump: boolean): number | null => {
    const cards = [...document.querySelectorAll<HTMLElement>('[data-testid="thumb"]')];
    const half = Math.floor(cards.length / 2);
    const idx = cards.findIndex((c) => Number(c.dataset["pres"]) === target);
    if (idx < 0 || cards[idx]?.getAttribute("aria-selected") !== "true") return null;
    const placed = idx === half || (Number(cards[0]?.dataset["pres"]) === 0 && idx < half) || (afterJump && idx > half);
    if (!placed) return null;
    const states = cards.flatMap((c) => {
      const s = c.querySelector("canvas")?.getAttribute("data-state");
      return s === undefined || s === null ? [] : [s];
    });
    if (states.some((s) => s === "loading")) return null;
    return states.filter((s) => s === "failed").length;
  };
  let lastStart = -Infinity;
  for (const [i, a] of plan.actions.entries()) {
    if (a.type === "wheel") {
      const bar = document.querySelector('[data-testid="thumbbar"]');
      if (bar === null) throw new Error("barre des vignettes absente");
      const t0 = performance.now();
      bar.dispatchEvent(new WheelEvent("wheel", { deltaY: 100 * a.frames, deltaMode: 0, bubbles: true, cancelable: true }));
      while (!farThumbsReady(a.from)) {
        if (performance.now() - t0 > plan.timeoutMs) throw new Error(`vignettes lointaines non prêtes (${a.from})`);
        await sleep(10);
      }
      out.wheelMs.push(performance.now() - t0);
      continue;
    }
    const target = a.type === "step" ? a.expect : a.to;
    // Saut vers l'image déjà affichée : rien ne changerait à l'écran, et la série continuerait avant la
    // réponse de `goto_frame` (qui annulait alors le pas suivant : 14 §4.2).
    if (a.type === "jump" && !a.measure && pres() === target) continue;
    if (a.measure && plan.paceMs > 0) {
      const wait = plan.paceMs - (performance.now() - lastStart);
      if (wait > 0) await sleep(wait);
    }
    const gate = a.type === "step" ? await targetsKnown(a.key) : 0;
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    const name = `ma-bench:${plan.label}:${i}`;
    const t0 = performance.now();
    lastStart = t0;
    performance.mark(`${name}:start`);
    if (a.type === "step") {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: a.key, code: a.key, bubbles: true, cancelable: true }));
    } else {
      const input = document.querySelector<HTMLInputElement>('[data-testid="goto-input"]');
      if (input === null) throw new Error("champ « Aller à » absent");
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, String(a.to));
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true, cancelable: true }));
    }
    const committed = await shown(target, plan.timeoutMs);
    if (committed === null) {
      // Un dépassement n'est jamais une mesure : la série échoue (une image manquée décale toutes les suivantes).
      throw new Error(`${plan.label} : image ${target} non affichée en ${plan.timeoutMs} ms, action ${i} (vue : ${pres()})`);
    }
    const painted = await frame();
    performance.mark(`${name}:end`);
    performance.measure(name, `${name}:start`, `${name}:end`);
    if (a.measure) {
      out.ms.push(painted - t0);
      out.startMs.push(t0);
      if (a.type === "step") out.gateMs.push(gate);
      out.commitMs.push(committed - t0);
      const calls = (window as unknown as { __maBenchCalls?: { m: string; t0: number; t1: number }[] }).__maBenchCalls ?? [];
      const bytes = calls.filter((c) => c.m === "bytes:frame_pixels" && c.t1 >= t0 && c.t1 <= committed).at(-1);
      out.bytesMs.push(bytes === undefined ? NaN : bytes.t1 - t0);
      const c = plan.check === false ? null : code();
      if (c === null) out.unchecked += 1;
      else if (c !== target % plan.modulo) out.badPixels += 1;
    }
  }
  const last = plan.actions.at(-1);
  if (plan.thumbsAfter === true && last !== undefined && last.type !== "wheel") {
    const target = last.type === "step" ? last.expect : last.to;
    for (;;) {
      const failed = finalThumbs(target, last.type === "jump");
      if (failed !== null) {
        out.thumbsAfterMs = performance.now() - lastStart;
        out.thumbsFailed = failed;
        break;
      }
      if (performance.now() - lastStart > plan.timeoutMs) {
        throw new Error(`${plan.label} : vignettes de l'image ${target} non dessinées en ${plan.timeoutMs} ms`);
      }
      await sleep(5);
    }
  }
  return out;
}

/** Ouverture du panneau du rapport (Ctrl+2 deux fois : masqué, puis montré) jusqu'aux lignes lues (ms). */
export async function pageReportShow(total: string): Promise<number> {
  const key = (): boolean =>
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "2", code: "Digit2", ctrlKey: true, bubbles: true, cancelable: true }));
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  /** Instant de l'image peinte suivante ; sans image après 10 s, la série échoue (jamais d'attente muette). */
  const frame = (): Promise<number> =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`aucune image peinte en 10 s (requestAnimationFrame muet ; visibilité : ${document.visibilityState})`)),
        10_000,
      );
      requestAnimationFrame(() => {
        clearTimeout(timer);
        resolve(performance.now());
      });
    });
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  key();
  const hideStart = performance.now();
  while (document.querySelector('[data-testid="report-view"]') !== null) {
    if (performance.now() - hideStart > 10_000) throw new Error("rapport non masqué");
    await sleep(10);
  }
  await frame();
  const ready = (): boolean => {
    const totalText = document.querySelector('[data-testid="report-total"]')?.textContent ?? "";
    if (!totalText.replace(/[\u00a0\u202f]/g, " ").startsWith(total)) return false;
    const rows = [...document.querySelectorAll<HTMLElement>('[data-testid="report-row"]')];
    return rows.length > 0 && rows.every((r) => r.getAttribute("aria-busy") !== "true" && r.dataset["seq"] !== undefined);
  };
  performance.mark("ma-bench:report-show:start");
  const t0 = performance.now();
  key();
  await new Promise<void>((resolve, reject) => {
    const obs = new MutationObserver(() => {
      if (!ready()) return;
      obs.disconnect();
      clearTimeout(timer);
      resolve();
    });
    obs.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    const timer = setTimeout(() => {
      obs.disconnect();
      reject(new Error("rapport non affiché en 30 s"));
    }, 30_000);
  });
  const t1 = await frame();
  performance.mark("ma-bench:report-show:end");
  performance.measure("ma-bench:report-show", "ma-bench:report-show:start", "ma-bench:report-show:end");
  return t1 - t0;
}

/**
 * Fin du rapport (touche Fin dans la grille) jusqu'à la dernière ligne lue (ms), puis retour au
 * début ; `lastRowIndex` : rang attendu de la dernière ligne (contrôle du nombre de lignes).
 */
export async function pageReportEnd(lastRowIndex: number): Promise<number> {
  /** Instant de l'image peinte suivante ; sans image après 10 s, la série échoue (jamais d'attente muette). */
  const frame = (): Promise<number> =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`aucune image peinte en 10 s (requestAnimationFrame muet ; visibilité : ${document.visibilityState})`)),
        10_000,
      );
      requestAnimationFrame(() => {
        clearTimeout(timer);
        resolve(performance.now());
      });
    });
  const grid = document.querySelector<HTMLElement>('[data-testid="report-table"]');
  if (grid === null) throw new Error("grille du rapport absente");
  const rowCount = Number(grid.getAttribute("aria-rowcount"));
  if (rowCount !== lastRowIndex + 2) throw new Error(`grille de ${rowCount - 1} lignes, ${lastRowIndex + 1} attendues`);
  grid.focus();
  const last = (): boolean =>
    document.querySelector<HTMLElement>(`[data-testid="report-row"][aria-rowindex="${lastRowIndex + 2}"]`)?.dataset["seq"] !== undefined;
  performance.mark("ma-bench:report-end:start");
  const t0 = performance.now();
  grid.dispatchEvent(new KeyboardEvent("keydown", { key: "End", code: "End", bubbles: true, cancelable: true }));
  await new Promise<void>((resolve, reject) => {
    if (last()) {
      resolve();
      return;
    }
    const obs = new MutationObserver(() => {
      if (!last()) return;
      obs.disconnect();
      clearTimeout(timer);
      resolve();
    });
    obs.observe(document.body, { subtree: true, childList: true, attributes: true });
    const timer = setTimeout(() => {
      obs.disconnect();
      reject(new Error("dernière ligne non affichée en 30 s"));
    }, 30_000);
  });
  const t1 = await frame();
  performance.mark("ma-bench:report-end:end");
  performance.measure("ma-bench:report-end", "ma-bench:report-end:start", "ma-bench:report-end:end");
  grid.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", code: "Home", bubbles: true, cancelable: true }));
  return t1 - t0;
}

/** Relevé des changements de la progression du tableau de bord TR 101 290 (`tr-kpi-progress`). */
export function pageWatchProgress(): boolean {
  const w = window as unknown as { __maBenchProgress?: { t: number; text: string }[]; __maBenchProgressObs?: MutationObserver };
  w.__maBenchProgressObs?.disconnect();
  const seen: { t: number; text: string }[] = [];
  w.__maBenchProgress = seen;
  let last = "";
  const read = (): void => {
    const text = document.querySelector('[data-testid="tr-kpi-progress"]')?.textContent ?? "";
    if (text === last) return;
    last = text;
    seen.push({ t: performance.now(), text });
  };
  read();
  const obs = new MutationObserver(read);
  obs.observe(document.body, { subtree: true, childList: true, characterData: true });
  w.__maBenchProgressObs = obs;
  return true;
}

/** Changements relevés par `pageWatchProgress` (et arrêt du relevé). */
export function pageProgress(): { t: number; text: string }[] {
  const w = window as unknown as { __maBenchProgress?: { t: number; text: string }[]; __maBenchProgressObs?: MutationObserver };
  w.__maBenchProgressObs?.disconnect();
  return w.__maBenchProgress ?? [];
}

/** Tirage pseudo-aléatoire à graine fixe (mulberry32) : entiers de `[0, n)`. */
export function seeded(seed: number): (n: number) => number {
  let s = seed >>> 0;
  return (n: number): number => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4_294_967_296) * n);
  };
}

/** Graine des sauts (fixe : mêmes cibles dans la fenêtre et dans le navigateur). */
export const JUMP_SEED = 0x6d36;

/**
 * `count` cibles de saut dans `[0, total)`, jamais deux fois la même de suite ; la première n'est
 * jamais `current`, l'image affichée avant le premier saut (sinon le saut ne changerait rien et
 * serait mesuré à 0 ms).
 */
export function jumpTargets(total: number, count: number, current: number, seed = JUMP_SEED): number[] {
  const next = seeded(seed);
  const out: number[] = [];
  while (out.length < count) {
    const t = next(total);
    if (t !== (out.at(-1) ?? current)) out.push(t);
  }
  return out;
}

/** Image affichée à la fin de `actions` (dernier pas ou dernier saut). */
export function lastFrame(actions: NavAction[]): number {
  for (let i = actions.length - 1; i >= 0; i--) {
    const a = actions[i];
    if (a?.type === "step") return a.expect;
    if (a?.type === "jump") return a.to;
  }
  throw new Error("lastFrame : aucun pas ni saut");
}

/** Plans de navigation d'un fichier : `count` pas depuis `from` (le 1er exclu s'il suit un saut). */
export function stepActions(key: "ArrowRight" | "ArrowLeft", from: number, count: number, excludeFirst: boolean): NavAction[] {
  const dir = key === "ArrowRight" ? 1 : -1;
  const out: NavAction[] = [{ type: "jump", to: from, measure: false }];
  let at = from;
  if (excludeFirst) {
    at += dir;
    out.push({ type: "step", key, expect: at, measure: false });
  }
  for (let i = 0; i < count; i++) {
    at += dir;
    out.push({ type: "step", key, expect: at, measure: true });
  }
  return out;
}

/**
 * Pas avant cadencé, même forme que la série arrière : 200 pas, un toutes les 200 ms, le 1er après le
 * saut exclu. Les vignettes, demandées 150 ms après le dernier pas, tombent alors sur le pas suivant
 * (`docs/14-mesures-m7.md` §4.5), ce que la série avant sans pause ne montre pas. Départ au huitième de
 * la piste, loin des images des autres séries de pas.
 */
export function pacedNextPlan(file: string, total: number, modulo: number): NavPlan {
  return {
    label: `${file}-next-200ms`,
    actions: stepActions("ArrowRight", Math.floor(total / 8), 200, true),
    paceMs: 200,
    timeoutMs: 30_000,
    modulo,
    thumbsAfter: true,
  };
}

/** p50, p95, p99 et maximum (ms), au rang le plus proche. */
export function stats(values: number[]): { n: number; p50: number; p95: number; p99: number; max: number } {
  const v = [...values].sort((a, b) => a - b);
  const at = (q: number): number => v[Math.min(v.length - 1, Math.max(0, Math.ceil(q * v.length) - 1))] ?? NaN;
  return { n: v.length, p50: at(0.5), p95: at(0.95), p99: at(0.99), max: v.at(-1) ?? NaN };
}

/**
 * Garde de charge de la machine partagée : charge sur 1 min sous un tiers des cœurs, 4 au moins,
 * avant une série (décision du porteur du 2026-12-19 : 1,5 était trop strict pour un poste de
 * 12 cœurs dont la charge ambiante tourne autour de 2). Ancienne valeur : 1,5.
 */
export const LOAD_LIMIT = Math.max(4, cpus().length / 3);

/** Attente maximale de la garde de charge (30 min) : au-delà, échec, jamais une reprise pour cause de charge. */
export const CALM_TIMEOUT_MS = 30 * 60_000;

/** Attend que la charge sur 1 min passe sous `LOAD_LIMIT` ; rend la charge au lancement et l'attente. */
export async function waitCalm(): Promise<{ load: number; waitedS: number }> {
  const t0 = Date.now();
  for (;;) {
    const load = loadavg()[0] ?? 0;
    if (load < LOAD_LIMIT) return { load, waitedS: Math.round((Date.now() - t0) / 1000) };
    if (Date.now() - t0 > CALM_TIMEOUT_MS) throw new Error(`charge 1 min toujours à ${load} (limite ${LOAD_LIMIT}) après ${CALM_TIMEOUT_MS / 60_000} min d'attente : série non lancée`);
    await new Promise((r) => setTimeout(r, 10_000));
  }
}

/** Durée maximale d'une série de pas ou de sauts exécutée dans la page (la plus longue en prend 3 à 5). */
export const SERIES_LIMIT_MS = 15 * 60_000;

/**
 * Borne côté Node d'un travail envoyé à la page (`evaluate`, `execute`) : si la page se fige, le
 * travail n'a pas de fin ; au-delà de `ms`, échec avec `label` dans le message.
 */
export async function limited<T>(label: string, ms: number, work: Promise<T>): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const limit = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label} : page sans réponse après ${Math.round(ms / 1000)} s (limite côté banc)`)), ms);
  });
  try {
    return await Promise.race([work, limit]);
  } finally {
    clearTimeout(timer);
  }
}
