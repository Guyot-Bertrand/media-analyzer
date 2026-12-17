// Profil du fil de la page pendant 50 pas avant sur `uhd_big` (M7, Tâche 3 ; `docs/14-mesures-m7.md` §3).
// Lancé seulement avec `MA_MEASURE=1` (`playwright.config.ts` l'ignore sinon), jamais par la CI ; aucun
// `covers`. L'interface servie est une construction aux noms lisibles, dans un dossier temporaire
// (jamais `dist/`) : `npx vite build --minify false --sourcemap --outDir <dossier>`, puis `MA_PROFILE_STATIC=<dossier>`.
// Deux passes de 50 pas : trace CDP (temps par fonction), puis relevé des rendus React (hors trace : le
// parcours de l'arbre fausserait les temps). Résultats : `$MA_MEASURE_OUT/profile.json`,
// trace brute à côté (`profile-trace.json`, lisible dans les outils de Chromium).
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { SourceMap, type SourceMapPayload } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { analysesDone, bridgePerFile, expect, test } from "./fixtures";
import { limited, type NavAction, pageNav, pageWarmUp, SERIES_LIMIT_MS, stats, stepActions, waitCalm } from "./measure";

const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m7/ui", import.meta.url));
const STATIC = process.env["MA_PROFILE_STATIC"] ?? "";
const FROM = 15_500;
const STEPS = 50;
const TOP = 30;
const CATEGORIES = ["-*", "devtools.timeline", "v8.execute", "disabled-by-default-v8.cpu_profiler"];
/** Arrêt et lecture de la trace. */
const TRACE_LIMIT_MS = 120_000;

// Vide, le pont servirait le dossier courant : refusé avant tout lancement.
if (process.env["MA_MEASURE"] === "1" && STATIC.trim() === "") {
  throw new Error("MA_PROFILE_STATIC non définie ou vide : dossier de la construction lisible (npx vite build --minify false --sourcemap --outDir <dossier>)");
}

bridgePerFile({ staticDir: STATIC, settings: 'version = 1\n[analysis]\nlaunch = "always"\n[report]\nmute_after = 0\n' });
test.use({ viewport: { width: 1920, height: 1080 } });
test.skip(process.env["MA_MEASURE"] !== "1", "banc de mesure : MA_MEASURE=1");

// ---- Trace ----

interface CallFrame {
  functionName: string;
  url?: string;
  lineNumber?: number;
  columnNumber?: number;
}
interface ProfileNode {
  id: number;
  parent?: number;
  callFrame: CallFrame;
}
interface TraceEvent {
  name: string;
  ph: string;
  pid: number;
  tid: number;
  ts: number;
  dur?: number;
  id?: string;
  args: { name?: string; data?: { cpuProfile?: { nodes?: ProfileNode[]; samples?: number[] }; timeDeltas?: number[] } };
}

/** Module source d'une fonction du paquet construit, d'après les cartes de source (`--sourcemap`). */
function moduleIndex(dir: string): (frame: CallFrame) => string {
  const assets = join(dir, "assets");
  const maps = new Map(
    readdirSync(assets)
      .filter((n) => n.endsWith(".js.map"))
      .map((n) => [n.slice(0, -".map".length), new SourceMap(JSON.parse(readFileSync(join(assets, n), "utf8")) as SourceMapPayload)]),
  );
  if (maps.size === 0) throw new Error(`cartes de source absentes de ${assets} : construire avec --sourcemap`);
  return (frame) => {
    const url = frame.url ?? "";
    if (url === "") return frame.functionName.startsWith("(") ? "(navigateur)" : "(natif)";
    const map = maps.get(url.slice(url.lastIndexOf("/") + 1));
    if (map === undefined) return "(banc)";
    const entry = map.findEntry(frame.lineNumber ?? 0, frame.columnNumber ?? 0);
    return "originalSource" in entry ? entry.originalSource.replace(/^(\.\.\/)+/, "").replace(/^.*\/app\/(?=src\/|node_modules\/)/, "") : "(paquet)";
  };
}

/** Temps propre (ms) des événements de la chronologie du fil principal, par nom. */
function timelineSelf(events: TraceEvent[]): Map<string, number> {
  const out = new Map<string, number>();
  const stack: { name: string; end: number }[] = [];
  const add = (name: string, us: number): void => void out.set(name, (out.get(name) ?? 0) + us / 1000);
  for (const e of events.filter((x) => x.ph === "X" && x.dur !== undefined).sort((a, b) => a.ts - b.ts || (b.dur ?? 0) - (a.dur ?? 0))) {
    const dur = e.dur ?? 0;
    while ((stack.at(-1)?.end ?? Infinity) <= e.ts) stack.pop();
    const parent = stack.at(-1);
    if (parent !== undefined) add(parent.name, -dur);
    add(e.name, dur);
    stack.push({ name: e.name, end: e.ts + dur });
  }
  return out;
}

/** Temps propre et temps total du fil principal de la page, par fonction et par module. */
function analyse(events: TraceEvent[], moduleOf: (f: CallFrame) => string): Record<string, unknown> {
  const mains = new Set(events.filter((e) => e.name === "thread_name" && e.args.name === "CrRendererMain").map((e) => `${e.pid}:${e.tid}`));
  // Un profil par fil échantillonné : celui du fil principal qui a le plus d'échantillons.
  const profiles = events
    .filter((e) => e.name === "Profile" && mains.has(`${e.pid}:${e.tid}`))
    .map((p) => ({ p, chunks: events.filter((e) => e.name === "ProfileChunk" && e.pid === p.pid && e.id === p.id) }))
    .sort((a, b) => b.chunks.length - a.chunks.length);
  const main = profiles[0];
  if (main === undefined) throw new Error("trace sans profil du fil principal de la page");

  const nodes = new Map<number, ProfileNode>();
  const samples: number[] = [];
  const deltas: number[] = [];
  for (const c of main.chunks) {
    for (const n of c.args.data?.cpuProfile?.nodes ?? []) nodes.set(n.id, n);
    samples.push(...(c.args.data?.cpuProfile?.samples ?? []));
    deltas.push(...(c.args.data?.timeDeltas ?? []));
  }
  if (samples.length === 0) throw new Error("profil du fil principal vide");

  interface Cost {
    self: number;
    total: number;
  }
  const functions = new Map<string, Cost & { name: string; module: string }>();
  const modules = new Map<string, Cost>();
  const seenAdd = <T extends Cost>(map: Map<string, T>, key: string, make: () => T, ms: number, self: boolean, seen: Set<string>): void => {
    let v = map.get(key);
    if (v === undefined) map.set(key, (v = make()));
    if (self) v.self += ms;
    if (seen.has(key)) return;
    seen.add(key);
    v.total += ms;
  };
  let wall = 0;
  let idle = 0;
  samples.forEach((id, i) => {
    // Un échantillon vaut jusqu'au suivant.
    const ms = Math.max(0, deltas[i + 1] ?? 0) / 1000;
    wall += ms;
    const seenFn = new Set<string>();
    const seenMod = new Set<string>();
    let node = nodes.get(id);
    if (node?.callFrame.functionName === "(idle)") {
      idle += ms;
      return;
    }
    for (let first = true; node !== undefined; first = false) {
      const frame = node.callFrame;
      if (frame.functionName !== "(root)") {
        const name = frame.functionName === "" ? "(anonyme)" : frame.functionName;
        const module = moduleOf(frame);
        seenAdd(functions, `${module}|${name}|${frame.lineNumber ?? ""}`, () => ({ name, module, self: 0, total: 0 }), ms, first, seenFn);
        seenAdd(modules, module, () => ({ self: 0, total: 0 }), ms, first, seenMod);
      }
      node = node.parent === undefined ? undefined : nodes.get(node.parent);
    }
  });
  const busy = wall - idle;
  const r1 = (v: number): number => Math.round(v * 10) / 10;
  const cost = (c: Cost): Record<string, number> => ({
    selfMs: r1(c.self),
    selfPct: r1((100 * c.self) / busy),
    totalMs: r1(c.total),
    totalPct: r1((100 * c.total) / busy),
  });
  const fns = [...functions.values()];
  return {
    wallMs: r1(wall),
    busyMs: r1(busy),
    samples: samples.length,
    bySelf: [...fns].sort((a, b) => b.self - a.self).slice(0, TOP).map((f) => ({ name: f.name, module: f.module, ...cost(f) })),
    appByTotal: fns
      .filter((f) => f.module.startsWith("src/"))
      .sort((a, b) => b.total - a.total)
      .slice(0, TOP)
      .map((f) => ({ name: f.name, module: f.module, ...cost(f) })),
    modules: [...modules].sort((a, b) => b[1].self - a[1].self).slice(0, TOP).map(([module, c]) => ({ module, ...cost(c) })),
    timeline: [...timelineSelf(events.filter((e) => e.pid === main.p.pid && e.tid === main.p.tid))]
      .sort((a, b) => b[1] - a[1])
      .slice(0, TOP)
      .map(([name, ms]) => ({ name, selfMs: r1(ms) })),
  };
}

// ---- Rendus React ----

/** Rendus d'un composant ; `unchanged` : ni propriété ni état propre changés (parent ou contexte seul). */
interface Renders {
  mounts: number;
  renders: number;
  unchanged: number;
  /** Durée de ces rendus, descendants compris (ms) : construction avec `react-dom/profiling`, 0 sinon. */
  ms: number;
  /** Rendus où chaque propriété a changé d'identité. */
  props: Record<string, number>;
}

/**
 * Posée avant l'interface (`addInitScript`) : le crochet que React appelle à chaque validation, même en
 * production. Compte les rendus par composant quand `__maRenders` est un objet.
 */
function pageRenderHook(): void {
  interface Hook {
    memoizedState: unknown;
    queue?: unknown;
    next: Hook | null;
  }
  interface Fiber {
    tag: number;
    flags: number;
    actualDuration?: number;
    type: unknown;
    child: Fiber | null;
    sibling: Fiber | null;
    alternate: Fiber | null;
    memoizedProps: Record<string, unknown> | null;
    memoizedState: Hook | null;
  }
  const w = window as unknown as { __maRenders?: Record<string, Renders>; __REACT_DEVTOOLS_GLOBAL_HOOK__: unknown };
  const nameOf = (type: unknown): string => {
    const t = type as { name?: string; displayName?: string; type?: unknown; render?: unknown } | null;
    if (typeof type === "function") return t?.displayName ?? t?.name ?? "?";
    return t?.type !== undefined ? nameOf(t.type) : t?.render !== undefined ? nameOf(t.render) : "?";
  };
  const FUNCTION_TAGS = [0, 11, 14, 15];
  const entry = (f: Fiber): Renders => ((w.__maRenders as Record<string, Renders>)[nameOf(f.type)] ??= { mounts: 0, renders: 0, unchanged: 0, ms: 0, props: {} });
  const mounted = (f: Fiber): void => {
    if (FUNCTION_TAGS.includes(f.tag)) entry(f).mounts += 1;
    for (let c = f.child; c !== null; c = c.sibling) mounted(c);
  };
  const updated = (next: Fiber, prev: Fiber): void => {
    // Bit 1 de `flags` : la fonction du composant a été exécutée.
    if (FUNCTION_TAGS.includes(next.tag) && (next.flags & 1) !== 0) {
      const e = entry(next);
      e.renders += 1;
      e.ms += next.actualDuration ?? 0;
      const a = prev.memoizedProps ?? {};
      const b = next.memoizedProps ?? {};
      const changed = [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((k) => !Object.is(a[k], b[k]));
      for (const k of changed) e.props[k] = (e.props[k] ?? 0) + 1;
      let state = false;
      for (let x = prev.memoizedState, y = next.memoizedState; x !== null && y !== null; x = x.next, y = y.next) {
        if (y.queue !== null && y.queue !== undefined && !Object.is(x.memoizedState, y.memoizedState)) state = true;
      }
      if (changed.length === 0 && !state) e.unchanged += 1;
    }
    if (next.child === prev.child) return;
    for (let c = next.child; c !== null; c = c.sibling) {
      if (c.alternate === null) mounted(c);
      else updated(c, c.alternate);
    }
  };
  w.__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    renderers: new Map(),
    inject: () => 1,
    onCommitFiberRoot: (_id: number, root: { current: Fiber }) => {
      if (w.__maRenders !== undefined && root.current.alternate !== null) updated(root.current, root.current.alternate);
    },
    onCommitFiberUnmount: () => undefined,
    onPostCommitFiberRoot: () => undefined,
  };
}

// Avant l'ouverture de la page par `app`.
test.beforeEach(({ page }) => page.addInitScript(pageRenderHook));

test("profile fifty forward steps", async ({ browser, page, app }) => {
  test.setTimeout(40 * 60_000);
  await app.openFile("uhd_big.ts");
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: 600_000 });
  await analysesDone(page);
  await page.evaluate(pageWarmUp);

  const play = (label: string, actions: NavAction[]): Promise<number[]> =>
    limited(
      label,
      SERIES_LIMIT_MS,
      // Pas de lecture des pixels : elle entrerait dans le profil.
      page.evaluate(pageNav, { label, actions, paceMs: 0, timeoutMs: 30_000, modulo: 1000, check: false }).then((r) => r.ms),
    );
  const [jump, ...steps] = stepActions("ArrowRight", FROM, STEPS, false);
  if (jump === undefined) throw new Error("plan de pas vide");
  const start = async (label: string): Promise<{ load: number; waitedS: number }> => {
    await play(label, [jump]);
    const guard = await waitCalm();
    console.log(`[profil] ${new Date().toISOString()} ${label} : ${STEPS} pas, charge ${guard.load}`);
    return guard;
  };

  const guard = await start("profile-trace");
  await browser.startTracing(page, { categories: CATEGORIES });
  const traced = await play("profile-trace", steps);
  const buffer = await limited("arrêt de la trace", TRACE_LIMIT_MS, browser.stopTracing());
  const { traceEvents } = JSON.parse(buffer.toString("utf8")) as { traceEvents: TraceEvent[] };
  const profile = analyse(traceEvents, moduleIndex(STATIC));

  await start("profile-renders");
  await page.evaluate(() => void ((window as unknown as { __maRenders?: object }).__maRenders = {}));
  await play("profile-renders", steps);
  const renders = await page.evaluate(() => (window as unknown as { __maRenders: Record<string, Renders> }).__maRenders);

  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, "profile-trace.json"), buffer);
  writeFileSync(
    join(OUT, "profile.json"),
    JSON.stringify(
      {
        date: new Date().toISOString(),
        steps: STEPS,
        from: FROM,
        launchLoad: guard.load,
        waitedS: guard.waitedS,
        stepMs: stats(traced),
        ...profile,
        renders: Object.fromEntries(Object.entries(renders).sort((a, b) => b[1].renders + b[1].mounts - a[1].renders - a[1].mounts)),
      },
      null,
      2,
    ),
  );
});
