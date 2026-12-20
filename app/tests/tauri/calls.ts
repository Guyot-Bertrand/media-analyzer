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
  /** Ticket rendu par `request_frame` (celui de la lecture d'octets qui suit), `null` sinon. */
  ticket: number | null;
  /**
   * `nav_targets` et `request_frame` : retard (ms) d'un `setTimeout(0)` posé au même instant que
   * l'appel (fil de la page occupé) ; `null` sinon.
   */
  timerMs: number | null;
  /**
   * Octets du corps d'une réponse `frame://` d'état `ok`, relevés seulement quand la page a
   * `__maBenchSizes` vrai (série des transferts, PERF.XFER.01 : la copie du corps coûte du temps
   * à la page) ; `null` sinon, ou tant que le corps n'est pas lu.
   */
  size: number | null;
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
  const flight = window as unknown as { __maBenchInFlight?: number };
  flight.__maBenchInFlight = 0;
  const recorded = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (url.startsWith("frame://localhost/")) {
      // Octets (`frame_pixels`, `syntax_bytes`) : durée jusqu'aux en-têtes de la réponse.
      const t0 = performance.now();
      const res = await orig(input, init);
      const call: Call = {
        m: `bytes:${url.slice("frame://localhost/".length).split("?")[0]}`,
        t0,
        t1: performance.now(),
        job: null,
        request: url,
        ticket: null,
        timerMs: null,
        size: null,
      };
      (w.__maBenchCalls ??= []).push(call);
      const sizes = (window as unknown as { __maBenchSizes?: boolean }).__maBenchSizes === true;
      if (sizes && res.headers.get("x-ma-status") === "ok") {
        void res
          .clone()
          .arrayBuffer()
          .then((b) => (call.size = b.byteLength));
      }
      return res;
    }
    if (!url.startsWith("ipc://localhost/engine_call") || typeof init?.body !== "string") return orig(input, init);
    const payload = JSON.parse(init.body) as { method?: string; request?: { job?: number } };
    const method = String(payload.method);
    const timed = method === "nav_targets" || method === "request_frame";
    const t0 = performance.now();
    const timer = timed ? new Promise<number>((resolve) => setTimeout(() => resolve(performance.now() - t0), 0)) : null;
    const res = await orig(input, init);
    const t1 = performance.now();
    let ticket: number | null = null;
    let job: number | null = method === "job_result" ? Number(payload.request?.job) : null;
    if (job === null) {
      try {
        const v = (await res.clone().json()) as { type?: string; job?: number; value?: unknown } | null;
        if (v !== null && v.type === "deferred" && typeof v.job === "number") job = v.job;
        if (method === "request_frame" && typeof v?.value === "number") ticket = v.value;
      } catch {
        // Réponse non JSON : rien à relever.
      }
    }
    const call: Call = { m: method, t0, t1, job, request: payload.request ?? null, ticket, timerMs: null, size: null };
    (w.__maBenchCalls ??= []).push(call);
    void timer?.then((ms) => (call.timerMs = ms));
    return res;
  };
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    flight.__maBenchInFlight = (flight.__maBenchInFlight ?? 0) + 1;
    try {
      return await recorded(input, init);
    } finally {
      flight.__maBenchInFlight -= 1;
    }
  };
  return true;
}

/** Requêtes de la page envoyées et pas encore relevées (un appel n'est relevé qu'à sa réponse). */
export function pageInFlight(): number {
  return (window as unknown as { __maBenchInFlight?: number }).__maBenchInFlight ?? 0;
}

/** Rend les appels relevés depuis le dernier appel, et vide le relevé. */
export function pageCalls(): Call[] {
  const w = window as unknown as { __maBenchCalls?: Call[] };
  const out = w.__maBenchCalls ?? [];
  w.__maBenchCalls = [];
  return out;
}
