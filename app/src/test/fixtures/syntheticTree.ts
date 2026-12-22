// Arbre synthétique des tests de l'arbre de structure : TS à deux programmes. Programme 1 : PCR
// sur un PID dédié (0x01FF, aucun flux), vidéo H.264 0x0100 indexée, audio MPEG 0x0101 découpé
// en trames et en erreur (deux erreurs), SCTE-35 0x01F4 dont seul le transport est analysé ;
// programme 2 : audio MPEG 0x0201 sans message. `pcr` change le PCR_PID du programme 1. Pas des
// données du corpus ni des maquettes.
import type { NodeState, Structure, StructureNode } from "@contract";

function leaf(id: string, kind: StructureNode["kind"], state: NodeState = "ok", errors = 0): StructureNode {
  return { id, kind, state, errors, warnings: 0, children: [] };
}

export function syntheticTree(generation = 1, pcr = 0x01ff): Structure {
  const video = leaf("pid:256", {
    type: "stream",
    pid: 0x0100,
    stream_type: 0x1b,
    kind: { type: "video" },
    codec: "h264",
    carries_pcr: false,
    analyzed: true,
    video: 0x0100,
    analysis: "indexed",
  });
  const audio = leaf(
    "pid:257",
    {
      type: "stream",
      pid: 0x0101,
      stream_type: 0x03,
      kind: { type: "audio", codec: "mpeg_audio" },
      codec: null,
      carries_pcr: false,
      analyzed: false,
      video: null,
      analysis: "frames",
    },
    "error",
    2,
  );
  const scte = leaf("pid:500", {
    type: "stream",
    pid: 0x01f4,
    stream_type: 0x86,
    kind: { type: "scte35" },
    codec: null,
    carries_pcr: false,
    analyzed: false,
    video: null,
    analysis: "transport",
  });
  const audio2 = leaf("pid:513", {
    type: "stream",
    pid: 0x0201,
    stream_type: 0x03,
    kind: { type: "audio", codec: "mpeg_audio" },
    codec: null,
    carries_pcr: true,
    analyzed: false,
    video: null,
    analysis: "frames",
  });
  return {
    generation,
    root: {
      id: "ts",
      kind: { type: "transport_stream", ts_id: 7, packet_size: 188 },
      state: "error",
      errors: 2,
      warnings: 0,
      children: [
        leaf("pat", { type: "pat" }),
        {
          id: "prog:1",
          kind: { type: "program", program: 1, pmt_pid: 0x1000, pcr_pid: pcr, service_name: "Synthétique", provider: null },
          state: "error",
          errors: 2,
          warnings: 0,
          children: [video, audio, scte],
        },
        {
          id: "prog:2",
          kind: { type: "program", program: 2, pmt_pid: 0x1001, pcr_pid: 0x0201, service_name: null, provider: null },
          state: "ok",
          errors: 0,
          warnings: 0,
          children: [audio2],
        },
      ],
    },
  };
}

/** Variante OTT synthétique du manifeste (nœud `variant:<n>`). */
export function ottVariant(
  n: number,
  over: Partial<Extract<StructureNode["kind"], { type: "variant" }>> = {},
  state: NodeState = "ok",
  children: StructureNode[] = [],
): StructureNode {
  return {
    id: `variant:${n}`,
    kind: {
      type: "variant",
      variant: n,
      bandwidth: 6_000_000,
      resolution: [1920, 1080],
      codecs: "avc1.640028",
      analyzed: false,
      encrypted: false,
      error: null,
      listed_s: 60,
      reconstructed: null,
      reconstructed_s: null,
      ...over,
    },
    state,
    errors: 0,
    warnings: 0,
    children,
  };
}

/** Arbre OTT synthétique : manifeste HLS, `variants` variantes (aucun nœud par segment) et un rendu audio. */
export function syntheticOttTree(
  variants: StructureNode[] = [ottVariant(1)],
  manifest: Partial<Extract<StructureNode["kind"], { type: "manifest" }>> = {},
  audioAnalyzed = false,
): Structure {
  return {
    generation: 1,
    root: {
      id: "manifest",
      kind: { type: "manifest", format: "hls", live: false, encrypted: false, ...manifest },
      state: "ok",
      errors: 0,
      warnings: 0,
      children: [
        ...variants,
        {
          id: "rendition:0",
          kind: { type: "rendition", rendition: 0, kind: "audio", language: "fra", name: "aud", analyzed: audioAnalyzed },
          state: "ok",
          errors: 0,
          warnings: 0,
          children: [],
        },
      ],
    },
  };
}
