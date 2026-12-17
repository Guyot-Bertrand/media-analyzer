// Relevé des appels du moteur dans la page (banc de mesure, M6b puis M7). `pageInstrument` et
// `pageCalls` sont envoyées à la page par sérialisation (`browser.execute`) : elles doivent rester
// autonomes, sans aucune référence à une variable du module.

export interface Call {
  m: string;
  t0: number;
  t1: number;
  job: number | null;
  /** Requête envoyée au moteur (`engine_call`), ou adresse `frame://` pour les octets. */
  request: unknown;
}

/**
 * Enveloppe `fetch` (banc seulement) : `invoke` de Tauri passe par `fetch("ipc://localhost/<commande>")`
 * (`__TAURI_INTERNALS__.invoke` n'est pas modifiable) ; relève méthode, durée et tâche différée de
 * chaque `engine_call`.
 */
export function pageInstrument(): boolean {
  const w = window as unknown as { __maBenchCalls?: Call[] };
  if (w.__maBenchCalls !== undefined) return true;
  w.__maBenchCalls = [];
  const orig = window.fetch.bind(window);
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (url.startsWith("frame://localhost/")) {
      // Octets (`frame_pixels`, `syntax_bytes`) : durée jusqu'aux en-têtes de la réponse.
      const t0 = performance.now();
      const res = await orig(input, init);
      (w.__maBenchCalls ??= []).push({
        m: `bytes:${url.slice("frame://localhost/".length).split("?")[0]}`,
        t0,
        t1: performance.now(),
        job: null,
        request: url,
      });
      return res;
    }
    if (!url.startsWith("ipc://localhost/engine_call") || typeof init?.body !== "string") return orig(input, init);
    const payload = JSON.parse(init.body) as { method?: string; request?: { job?: number } };
    const method = String(payload.method);
    const t0 = performance.now();
    const res = await orig(input, init);
    const t1 = performance.now();
    let job: number | null = method === "job_result" ? Number(payload.request?.job) : null;
    if (job === null) {
      try {
        const v = (await res.clone().json()) as { type?: string; job?: number } | null;
        if (v !== null && v.type === "deferred" && typeof v.job === "number") job = v.job;
      } catch {
        // Réponse non JSON : rien à relever.
      }
    }
    (w.__maBenchCalls ??= []).push({ m: method, t0, t1, job, request: payload.request ?? null });
    return res;
  };
  return true;
}

/** Rend les appels relevés depuis le dernier appel, et vide le relevé. */
export function pageCalls(): Call[] {
  const w = window as unknown as { __maBenchCalls?: Call[] };
  const out = w.__maBenchCalls ?? [];
  w.__maBenchCalls = [];
  return out;
}
