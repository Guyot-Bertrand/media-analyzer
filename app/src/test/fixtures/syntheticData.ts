// Moteur factice du panneau Données : la piste synthétique de la navigation (`syntheticNav`),
// plus `frame_data` (HEVC 1280 × 720 Main 10, POC = rang de présentation, instant de l'index
// différent du PTS du flux), `seq_stats` et `alignment` (une piste audio, une de sous-titres).
// Pas des données du corpus ni des maquettes.
import type { Alignment, AlignStatusName, FrameData, SeqStats } from "@contract";
import { SYNTHETIC_NAV_FRAMES, syntheticFrameItem, syntheticNavEngine, type SyntheticNav } from "./syntheticNav";

/** Instant de l'index d'une image : jamais égal au PTS du flux (`syntheticFrameItem`). */
export const syntheticIndexTime = (pres: number): number => 7_000 + pres * 1_800;

export function syntheticFrameData(decode_idx: number, video: number): FrameData {
  const item = syntheticFrameItem(decode_idx);
  return {
    video,
    entry: {
      decode_idx,
      pres_idx: decode_idx,
      time: syntheticIndexTime(decode_idx),
      picture: item.picture,
      rap: item.rap,
      leading: "none",
    },
    size: 12_345 + decode_idx,
    poc: decode_idx,
    pic: {
      picture: item.picture,
      nal_unit_type: item.picture === "I" ? 19 : 1,
      nal_unit_name: item.picture === "I" ? "IDR_W_RADL" : "TRAIL_R",
      temporal_reference: null,
      structure: "frame",
      scan: "progressive",
      slices: 1,
      tiles: 1,
      param_sets: item.param_sets,
      timecode: null,
      afd: null,
    },
    sequence: {
      codec: "hevc",
      profile: { type: "name", name: "Main 10" },
      level: { type: "msg", message: { id: "syn-level", params: [["major", { type: "int", value: 4 }], ["minor", { type: "int", value: 0 }]] } },
      tier: { type: "name", name: "Main" },
      width: 1280,
      height: 720,
      coded_width: 1280,
      coded_height: 720,
      frame_rate: { num: 50, den: 1 },
      scan: "progressive",
      sar: { num: 1, den: 1 },
      dar: { num: 16, den: 9 },
      chroma: "c420",
      bit_depth_luma: 10,
      bit_depth_chroma: 10,
      ctb_size: 32,
    },
    grids: [],
    tiles: null,
  };
}

export function syntheticSeqStats(video: number): SeqStats {
  return { video, published: SYNTHETIC_NAV_FRAMES, duration: SYNTHETIC_NAV_FRAMES * 1_800, mean_bps: 800_000 };
}

export function syntheticAlignment(video: number, pres_idx: number, audioStatus: AlignStatusName): Alignment {
  const pts = syntheticFrameItem(pres_idx).pts ?? 0;
  return {
    video,
    pres_idx,
    order: "presentation",
    time: syntheticIndexTime(pres_idx),
    duration: 1_800,
    captions: false,
    tracks: [
      {
        pid: 0x0101,
        kind: { type: "audio", codec: "ac3" },
        unit: "audio_frame",
        rule: "overlap",
        status: audioStatus,
        units: [0, 1].map((i) => ({
          pid: 0x0101,
          unit_idx: pres_idx * 2 + i,
          offset: 1_000 + i,
          size: 768,
          kind: "audio_frame" as const,
          time_kind: "pts" as const,
          pts33: pts + i * 960,
          duration: 2_880,
          time: syntheticIndexTime(pres_idx) + i * 960,
          seg: 0,
          seg_hint: 0,
          damaged: false,
        })),
        unplaced: 0,
      },
      {
        pid: 0x01f4,
        kind: { type: "scte35" },
        unit: "section",
        rule: "starts_in",
        status: { type: "complete" },
        units: [
          {
            pid: 0x01f4,
            unit_idx: 0,
            offset: 2_000,
            size: 20,
            kind: "section",
            time_kind: "arrival",
            pts33: pts + 300,
            duration: null,
            time: syntheticIndexTime(pres_idx),
            seg: 0,
            seg_hint: 0,
            damaged: false,
          },
        ],
        unplaced: 0,
      },
    ],
  };
}

/** Moteur factice : navigation, plus les trois requêtes du panneau Données. */
export function syntheticDataEngine(o: { audioStatus?: AlignStatusName } = {}): SyntheticNav {
  const nav = syntheticNavEngine();
  nav.transport.on("frame_data", (r) => ({ type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, r.video) }));
  nav.transport.on("seq_stats", (r) => ({ type: "ready", session: r.session, value: syntheticSeqStats(r.video) }));
  nav.transport.on("alignment", (r) => ({
    type: "ready",
    session: r.session,
    value: syntheticAlignment(r.video, r.pres_idx, o.audioStatus ?? { type: "complete" }),
  }));
  return nav;
}
