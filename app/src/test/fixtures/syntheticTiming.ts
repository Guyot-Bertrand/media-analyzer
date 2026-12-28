// Moteur factice de l'onglet Timing : 100 s à 25 images/s (image n à n × 40 ms, ordre de décodage =
// présentation), marge qui baisse de 500 à 0 ms, rupture à 60,07 s, trois défauts. Pas des données du corpus.
//
// Aussi irrégulier que le vrai moteur : un point part au début de sa tranche de 100 ms, rarement sur une image ;
// des points voisins couvrent 11 ou 12 tranches ; la rupture tombe dans une tranche, qui mêle ses deux côtés.
import type { CurveInfo, CurveName, EpisodeView, PictureTiming, SeriesPoint, SeriesQuery, TimingSeries, TimingView } from "@contract";
import type { FakeTransport } from "../fakeTransport";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";
import { syntheticFrameItem } from "./syntheticNav";

export const TIMING_MS = 27_000;
export const TIMING_S = 27_000_000;
const FRAME = 40 * TIMING_MS;
export const TIMING_DURATION = 100 * TIMING_S;
export const TIMING_BREAK = 60.07 * TIMING_S;
/** Première image d'après la rupture. */
export const TIMING_AFTER = 1502;
const SLICE = 100 * TIMING_MS;
/** Points au plus par courbe : 1 000 tranches ne s'y partagent pas en parts égales. */
const POINTS = 90;

/** Instant exact de l'image `n`. */
export const timingInstant = (n: number): number => (n < TIMING_AFTER ? n * FRAME : TIMING_BREAK + (n - TIMING_AFTER) * FRAME);
/** Première image à partir de l'instant `t`. */
const firstFrom = (t: number): number => {
  const before = Math.ceil(t / FRAME);
  return before < TIMING_AFTER ? before : TIMING_AFTER + Math.max(0, Math.ceil((t - TIMING_BREAK) / FRAME));
};
/** Valeur d'une courbe à l'image `n` ; l'écart audio/vidéo change de l'autre côté de la rupture. */
export const timingValue = (curve: CurveName, n: number): number => (curve === "margin" ? 500 - n / 5 : curve === "cadence" ? 0 : n < TIMING_AFTER ? 1 : 3) * TIMING_MS;

export function syntheticEpisode(over: Partial<EpisodeView> = {}): EpisodeView {
  return {
    id: "tim-margin-low",
    severity: "warning",
    start: 80 * TIMING_S,
    end: 90 * TIMING_S,
    worst: 12.5 * TIMING_MS,
    worst_idx: 2200,
    first_idx: 2000,
    count: 250,
    message: 41,
    hint: "tim-margin-low-hint",
    ...over,
  };
}

export const TIMING_EPISODES: EpisodeView[] = [
  syntheticEpisode({ id: "tim-cadence-step", severity: "info", start: 20 * TIMING_S, end: 20 * TIMING_S, worst: 40 * TIMING_MS, worst_idx: 500, first_idx: 500, count: 1, message: 40, hint: "tim-cadence-step-hint" }),
  syntheticEpisode(),
  syntheticEpisode({ id: "buf-late", severity: "error", start: 95 * TIMING_S, end: 99 * TIMING_S, worst: -38 * TIMING_MS, worst_idx: 2450, first_idx: 2375, count: 100, message: null, hint: "buf-late-hint" }),
];

export function syntheticCurve(id: CurveName, over: Partial<CurveInfo> = {}): CurveInfo {
  const cadence = id === "margin" ? null : ({ num: 25, den: 1, source: "declared", ppm: null, varies: false } as const);
  return { id, available: true, reason: null, estimated: false, max: null, unit: "ticks", cadence, ...over };
}

export function syntheticTimingView(over: Partial<TimingView> = {}): TimingView {
  return {
    video: SYNTHETIC_VIDEO,
    audio: [{ track: 0x0101, compared: true }],
    duration: TIMING_DURATION,
    breaks: [{ at: TIMING_BREAK, cause: "pcr_pid", first_idx: TIMING_AFTER }],
    curves: [syntheticCurve("margin"), syntheticCurve("cadence"), syntheticCurve("av")],
    episodes: TIMING_EPISODES,
    episodes_total: TIMING_EPISODES.length,
    verdict: "error",
    rules: { threshold_ms: 40, timing: true, buffer: true },
    timing: { type: "done" },
    buffers: { type: "off" },
    buffers_wait: "on_demand",
    unjudged: [],
    stale: false,
    ...over,
  };
}

/** Points groupés comme par le moteur ; celui qui contient la rupture est marqué, et un point nul le suit. */
export function syntheticTimingSeries(q: SeriesQuery): TimingSeries {
  const to = Math.min(q.to, TIMING_DURATION);
  const start = Math.floor(Math.max(0, q.from) / SLICE);
  const slices = Math.ceil(to / SLICE) - start;
  const count = Math.min(slices, q.points, POINTS);
  const edge = (i: number): number => (start + Math.floor((i * slices) / count)) * SLICE;
  return {
    from: q.from,
    to: q.to,
    complete_to: null,
    series: q.curves.map((curve) => {
      const points: SeriesPoint[] = [];
      const seen: number[] = [];
      for (let i = 0; i < count; i++) {
        const [t, end] = [edge(i), edge(i + 1)];
        const [first, last] = [firstFrom(t), firstFrom(end) - 1];
        if (last < first) continue;
        const values = [timingValue(curve, first), timingValue(curve, last)];
        seen.push(...values);
        const broken = t < TIMING_BREAK && TIMING_BREAK < end;
        points.push({ t, min: Math.min(...values), max: Math.max(...values), idx: first, ...(broken ? { broken } : {}) });
        if (broken) points.push({ t: TIMING_BREAK, min: null, max: null, idx: null });
      }
      const slope = to - q.from >= 10 * TIMING_S ? { slope_ms_per_hour: curve === "margin" ? -18_000 : 0 } : { slope_ms_per_hour: null, no_slope: "short" as const };
      return { curve, points, stats: { min: Math.min(...seen), max: Math.max(...seen), ...slope, max_step: curve === "margin" ? -5_400 : 0, partial: false } };
    }),
  };
}

/** Horodatages de l'image `idx`, avec son instant sur l'axe. */
export function syntheticTimingPicture(video: number, idx: number, over: Partial<PictureTiming> = {}): PictureTiming {
  return {
    video,
    decode_idx: idx,
    arrival_first: 0,
    arrival_last: 0,
    dts: 0,
    pts: 0,
    dts_derived: false,
    margin: timingValue("margin", idx),
    margin_reason: null,
    pes: 0,
    size: 1000,
    at: timingInstant(idx),
    eb_delay: null,
    ...over,
  };
}

/** Réponses de l'onglet Timing posées sur `transport` ; `view` est relu à chaque demande. */
export function timingEngine(transport: FakeTransport, view: (video: number) => TimingView = (video) => syntheticTimingView({ video })): FakeTransport {
  return transport
    .on("timing_view", (r) => ({ type: "ready", session: r.session, value: view(r.video) }))
    .on("timing_series", (r) => ({ type: "ready", session: r.session, value: syntheticTimingSeries(r.query) }))
    .on("timing_picture", (r) => ({ type: "ready", session: r.session, value: syntheticTimingPicture(r.video, r.decode_idx) }))
    .on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 2500, items: [syntheticFrameItem(r.pres_idx)] },
    }))
    .on("analyses", (r) => ({
      session: r.session,
      value: {
        analyses: [
          { kind: "timing", available: true, current: null, auto: true },
          { kind: "buffers", available: true, current: null, auto: false },
        ],
        videos: [],
      },
    }));
}
