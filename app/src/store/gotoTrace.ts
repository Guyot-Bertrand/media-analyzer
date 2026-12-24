// Trace d'un saut « Aller à » (Tâche 0b de M8c, PERF.OPEN.01) : chaque étape et chaque fin d'un saut,
// silencieuse ou non, avec sa cause. Inerte hors banc : seule la sonde du banc de mesure
// (`pageJumpBeyond`) pose `window.__maGotoTrace` (un tableau), qu'elle relit et publie avec son
// résultat ; chaque entrée est aussi écrite par `console.debug`.

/** Note l'étape `event` d'un saut, si la sonde l'a demandé. */
export function gotoTrace(event: string, detail: Record<string, unknown> = {}): void {
  const w = globalThis as { __maGotoTrace?: unknown };
  if (!Array.isArray(w.__maGotoTrace)) return;
  const entry = { t: Math.round(performance.now()), event, ...detail };
  (w.__maGotoTrace as unknown[]).push(entry);
  console.debug("[goto]", entry);
}
