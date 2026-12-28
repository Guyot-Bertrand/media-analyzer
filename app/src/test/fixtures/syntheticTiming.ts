// Moteur factice de l'onglet Timing : 100 s à 25 images/s (image n à n × 40 ms, ordre de décodage =
// présentation), marge qui baisse de 500 à 0 ms, rupture à 60 s, trois défauts. Pas des données du corpus.
import type { CurveInfo, CurveName, EpisodeView, SeriesQuery, TimingSeries, TimingView } from "@contract";
import type { FakeTransport } from "../fakeTransport";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";
import { syntheticFrameItem } from "./syntheticNav";

export const TIMING_MS = 27_000;
export const TIMING_S = 27_000_000;
const FRAME = 40 * TIMING_MS;
export const TIMING_DURATION = 100 * TIMING_S;
export const TIMING_BREAK = 60 * TIMING_S;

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
    breaks: [{ at: TIMING_BREAK, cause: "pcr_pid", first_idx: 1500 }],
    curves: [syntheticCurve("margin"), syntheticCurve("cadence"), syntheticCurve("av")],
    episodes: TIMING_EPISODES,
    episodes_total: TIMING_EPISODES.length,
    verdict: "error",
    rules: { threshold_ms: 40, timing: true, buffer: true },
    timing: { type: "done" },
    buffers: { type: "off" },
    unjudged: [],
    stale: false,
    ...over,
  };
}

/** Une image par point, 100 au plus par courbe ; un point nul à la rupture. */
export function syntheticTimingSeries(q: SeriesQuery): TimingSeries {
  const to = Math.min(q.to, TIMING_DURATION);
  const first = Math.max(0, Math.ceil(q.from / FRAME));
  const last = Math.ceil(to / FRAME) - 1;
  const step = Math.max(1, Math.ceil((last - first + 1) / 100));
  const value = (curve: CurveName, n: number): number => (curve === "margin" ? 500 - n / 5 : curve === "cadence" ? 0 : 1) * TIMING_MS;
  return {
    from: q.from,
    to: q.to,
    complete_to: null,
    series: q.curves.map((curve) => {
      const points: TimingSeries["series"][number]["points"] = [];
      for (let n = first; n <= last; n += step) {
        const t = n * FRAME;
        const before = points.at(-1);
        if (before !== undefined && before.t < TIMING_BREAK && t >= TIMING_BREAK) points.push({ t: TIMING_BREAK, min: null, max: null, idx: null });
        points.push({ t, min: value(curve, Math.min(last, n + step - 1)), max: value(curve, n), idx: n });
      }
      const long = to - q.from >= 10 * TIMING_S;
      const at = [value(curve, last), value(curve, first)] as const;
      return { curve, points, stats: { min: at[0], max: at[1], slope_ms_per_hour: long ? (curve === "margin" ? -18_000 : 0) : null, max_step: curve === "margin" ? -5_400 : 0, partial: false } };
    }),
  };
}

/** Réponses de l'onglet Timing posées sur `transport` ; `view` est relu à chaque demande. */
export function timingEngine(transport: FakeTransport, view: (video: number) => TimingView = (video) => syntheticTimingView({ video })): FakeTransport {
  return transport
    .on("timing_view", (r) => ({ type: "ready", session: r.session, value: view(r.video) }))
    .on("timing_series", (r) => ({ type: "ready", session: r.session, value: syntheticTimingSeries(r.query) }))
    .on("timing_picture", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        video: r.video,
        decode_idx: r.decode_idx,
        arrival_first: 0,
        arrival_last: 0,
        dts: 0,
        pts: 0,
        dts_derived: false,
        margin: (500 - r.decode_idx / 5) * TIMING_MS,
        margin_reason: null,
        pes: 0,
        size: 1000,
        eb_delay: null,
      },
    }))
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
          { kind: "buffers", available: false, current: null, auto: false },
        ],
        videos: [],
      },
    }));
}
