// Données synthétiques des tests du store et des vues : session prête sur un TS à un programme
// (audio 0x0101 listé avant la vidéo 0x0100), arbre de structure et réglages. Pas des données du
// corpus ni des maquettes.
import type { AnalysisWait, JobInfo, JobState, Session, Settings, Structure } from "@contract";

export const SYNTHETIC_VIDEO = 0x0100;

/** Session `ready` numéro `session`. */
export function syntheticReadySession(session = 1): Session {
  return {
    session,
    state: "ready",
    file: {
      path: "/synthetic/one_program.ts",
      name: "one_program.ts",
      size: 1_880_000,
      root: { type: "transport_stream", packet_size: 188, arrival: "estimated" },
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
      videos: [{ video: SYNTHETIC_VIDEO, codec: "h264", program: 1, published: 25 }],
      video: SYNTHETIC_VIDEO,
    },
    error: null,
    suggested: null,
  };
}

/** Session en cours d'ouverture. */
export function syntheticOpeningSession(session: number): Session {
  return { session, state: "opening", file: null, error: null, suggested: null };
}

/** Arbre : TS → PAT, programme 1 → audio 0x0101, vidéo 0x0100. */
export function syntheticStructure(generation = 1): Structure {
  return {
    generation,
    root: {
      id: "ts",
      kind: { type: "transport_stream", ts_id: 1, packet_size: 188 },
      state: "ok",
      errors: 0,
      warnings: 0,
      children: [
        { id: "pat", kind: { type: "pat" }, state: "ok", errors: 0, warnings: 0, children: [] },
        {
          id: "prog:1",
          kind: {
            type: "program",
            program: 1,
            pmt_pid: 0x1000,
            pcr_pid: SYNTHETIC_VIDEO,
            service_name: null,
            provider: null,
          },
          state: "ok",
          errors: 0,
          warnings: 0,
          children: [
            {
              id: "pid:257",
              kind: {
                type: "stream",
                pid: 0x0101,
                stream_type: 0x0f,
                kind: { type: "audio", codec: null },
                codec: null,
                carries_pcr: false,
                analyzed: false,
                video: null,
                analysis: "transport",
              },
              state: "ok",
              errors: 0,
              warnings: 0,
              children: [],
            },
            {
              id: "pid:256",
              kind: {
                type: "stream",
                pid: SYNTHETIC_VIDEO,
                stream_type: 0x1b,
                kind: { type: "video" },
                codec: "h264",
                carries_pcr: true,
                analyzed: true,
                video: SYNTHETIC_VIDEO,
                analysis: "indexed",
              },
              state: "ok",
              errors: 0,
              warnings: 0,
              children: [],
            },
          ],
        },
      ],
    },
  };
}

export function syntheticSettings(): Settings {
  return {
    version: 1,
    ui: { language: "fr", theme: "dark", hex_uppercase: true },
    video: { hw_decode: "off", jump_gops: 1 },
    analysis: { launch: "always" },
    report: { mute_after: 1000 },
    tr101290: {
      enabled: ["1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "2.1", "2.2"],
      pat_interval_ms: 500,
      pmt_interval_ms: 500,
      pid_missing_ms: 5000,
      pid_missing_all_streams: false,
      pcr_interval_ms: 40,
      pcr_discontinuity_ms: 100,
      pcr_accuracy_ns: 500,
      pts_interval_ms: 700,
      ignore_tei: false,
      mean_rate_window_s: 60,
    },
    formats: { extensions: {} },
  };
}

/** Réglages sous lesquels le moteur donne la raison `wait`. */
export function syntheticSettingsFor(wait: AnalysisWait): Settings {
  const s = syntheticSettings();
  const on = wait !== "no_rule";
  return {
    ...s,
    analysis: { launch: wait === "on_demand" ? "on_demand" : "auto" },
    video: { ...s.video, hw_decode: "auto" },
    conformance: { auto: wait !== "conformance_off", order: on, profile: on, level: on, output: on, systems: on, dvb: false, hdr: on },
  };
}

export function syntheticJob(job: number, state: JobState, session = 1): JobInfo {
  return {
    job,
    session,
    kind: "transport",
    priority: "background",
    state,
    progress: state === "done" ? 1 : 0,
    step: null,
    runs: [],
    error: null,
  };
}
