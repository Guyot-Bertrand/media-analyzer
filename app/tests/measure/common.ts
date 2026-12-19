// Pilotage commun des bancs de mesure (M7, Tâche 14) : fenêtre Tauri (`tests/tauri/measure.e2e.ts`,
// WebdriverIO) et navigateur (`tests/bridge/measure.spec.ts`, Playwright). Relevé des séries
// (`recorder` : `record`, `save`), résumé d'une série de navigation (`summary`), série bornée
// (`navWith`) et séries de pas et de sauts d'un fichier (`navSeries`). Ce qui diffère entre les deux
// modes (exécution dans la page, contrôles avant une série, relevé des appels du moteur) est passé
// en paramètre. Lancé seulement avec `MA_MEASURE=1`, jamais par la CI ; aucun `covers`.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  jumpTargets,
  lastFrame,
  limited,
  type NavPlan,
  type NavResult,
  SERIES_LIMIT_MS,
  stats,
  stepActions,
  waitCalm,
} from "../bridge/measure";

/** Charge sur 1 min (relevé, pas une garde). */
export function loadNow(): number {
  return Number(readFileSync("/proc/loadavg", "utf8").split(" ")[0]);
}

/** Séries d'un banc et leur fichier de résultats, réécrit après chaque série. */
export interface Recorder {
  results: Record<string, unknown>;
  series: unknown[];
  save: () => void;
  /**
   * Série `name` : garde de charge (`waitCalm`), contrôle `before` du banc, puis `run` ; sa valeur est
   * ajoutée aux séries avec la charge au lancement et à la fin, et le fichier réécrit.
   */
  record: (name: string, run: () => Promise<Record<string, unknown>>) => Promise<void>;
}

/** Relevé des séries d'un banc dans `out/file` ; `before` : contrôle avant chaque série. */
export function recorder(out: string, file: string, before: () => Promise<void> = async () => {}): Recorder {
  const results: Record<string, unknown> = { started: new Date().toISOString(), series: [] as unknown[] };
  const series = results["series"] as unknown[];
  const save = (): void => {
    mkdirSync(out, { recursive: true });
    writeFileSync(join(out, file), JSON.stringify(results, null, 2));
  };
  const record = async (name: string, run: () => Promise<Record<string, unknown>>): Promise<void> => {
    const guard = await waitCalm();
    await before();
    const started = new Date().toISOString();
    console.log(`[mesure] ${started} ${name}`);
    const value = await run();
    console.log(`[mesure] ${new Date().toISOString()} ${name} fini`);
    series.push({ name, started, launchLoad: guard.load, waitedS: guard.waitedS, endLoad: loadNow(), ...value });
    save();
  };
  return { results, series, save, record };
}

/** Résumé d'une série de navigation : statistiques, contrôle d'images, valeurs brutes. */
export function summary(r: NavResult): Record<string, unknown> {
  return {
    ...stats(r.ms),
    commit: stats(r.commitMs),
    bytes: stats(r.bytesMs.filter((v) => !Number.isNaN(v))),
    ...(r.gateMs.length > 0 ? { gate: stats(r.gateMs) } : {}),
    badPixels: r.badPixels,
    unchecked: r.unchecked,
    ...(r.thumbsAfterMs !== null ? { thumbsAfterMs: r.thumbsAfterMs, thumbsFailed: r.thumbsFailed } : {}),
    startMs: r.startMs,
    commitRaw: r.commitMs,
    raw: r.ms.map((v) => Math.round(v * 10) / 10),
  };
}

/** Plan joué dans la page (fenêtre : `browser.execute` ; navigateur : `page.evaluate`). */
export type Nav = (plan: NavPlan) => Promise<NavResult>;

/** `exec` borné côté Node à `SERIES_LIMIT_MS` : une page figée fait échouer la série. */
export function navWith(exec: Nav): Nav {
  return (plan) => limited(plan.label, SERIES_LIMIT_MS, exec(plan));
}

/** Enveloppe d'une série (relevé des appels du moteur dans la fenêtre) ; sans effet par défaut. */
export type Wrap = (name: string, run: () => Promise<Record<string, unknown>>) => Promise<Record<string, unknown>>;

/** Pas précédents de `navSeries` (200, depuis la moitié des longs fichiers). */
function prevActionsOf(total: number): ReturnType<typeof stepActions> {
  return stepActions("ArrowLeft", total > 1000 ? Math.floor(total / 2) : total - 1, 200, true);
}

/** Image d'où partent les sauts de `navSeries` : la dernière des pas précédents. */
export function jumpStart(total: number): number {
  return lastFrame(prevActionsOf(total));
}

/**
 * Série `${file}:jump` : `jumps` sauts depuis `jumpStart(total)` (graine fixe : mêmes cibles dans
 * les deux modes et dans les deux passes de décodage de la fenêtre).
 */
export async function jumpSeries(rec: Recorder, nav: Nav, file: string, total: number, modulo: number, jumps: number, wrap: Wrap = (_, run) => run()): Promise<void> {
  await rec.record(`${file}:jump`, () =>
    wrap(`${file}:jump`, async () => {
      const targets = jumpTargets(total, jumps, jumpStart(total));
      const r = await nav({
        label: `${file}-jump`,
        actions: targets.map((to) => ({ type: "jump", to, measure: true })),
        paceMs: 0,
        timeoutMs: 30_000,
        modulo,
        thumbsAfter: true,
      });
      return { ...summary(r), first50: stats(r.ms.slice(0, 50)) };
    }),
  );
}

/**
 * 200 pas suivants, 200 précédents (un toutes les 200 ms, le 1er après le saut exclu), `jumps` sauts
 * (`jumpSeries`). Départs au quart et à la moitié des longs fichiers.
 */
export async function navSeries(
  rec: Recorder,
  nav: Nav,
  file: string,
  total: number,
  modulo: number,
  jumps: number,
  wrap: Wrap = (_, run) => run(),
): Promise<void> {
  const fwdFrom = total > 1000 ? Math.floor(total / 4) : 0;
  const prevActions = prevActionsOf(total);
  await rec.record(`${file}:next`, () =>
    wrap(`${file}:next`, async () =>
      summary(
        await nav({ label: `${file}-next`, actions: stepActions("ArrowRight", fwdFrom, 200, false), paceMs: 0, timeoutMs: 30_000, modulo, thumbsAfter: true }),
      ),
    ),
  );
  await rec.record(`${file}:prev`, () =>
    wrap(`${file}:prev`, async () =>
      summary(await nav({ label: `${file}-prev`, actions: prevActions, paceMs: 200, timeoutMs: 30_000, modulo, thumbsAfter: true })),
    ),
  );
  await jumpSeries(rec, nav, file, total, modulo, jumps, wrap);
}
