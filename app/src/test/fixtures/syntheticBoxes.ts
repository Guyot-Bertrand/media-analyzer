// Boîtes ISO BMFF synthétiques des tests de l'arbre des boîtes (M8b, UI.BOX.01) : un segment CMAF
// (`styp`, `emsg`, `moof` › `mfhd`, `traf` › `tfhd`, `tfdt`, `trun`, puis `mdat`) et un MP4 non
// fragmenté (`ftyp`, `moov` › `trak` › … › `stsz`, `mdat`).
import type { BoxDetail, BoxMapBlock, BoxPage, BoxView, Severity } from "@contract";

const NAMES: Record<string, string> = {
  styp: "Segment Type Box",
  emsg: "Event Message Box",
  moof: "Movie Fragment Box",
  mfhd: "Movie Fragment Header Box",
  traf: "Track Fragment Box",
  tfhd: "Track Fragment Header Box",
  tfdt: "Track Fragment Decode Time Box",
  trun: "Track Fragment Run Box",
  mdat: "Media Data Box",
  ftyp: "File Type Box",
  moov: "Movie Box",
  trak: "Track Box",
  mdia: "Media Box",
  minf: "Media Information Box",
  stbl: "Sample Table Box",
  stsz: "Sample Size Box",
  stss: "Sync Sample Box",
  free: "Free Space Box",
  elst: "Edit List Box",
};

/** Boîte d'un niveau : en-tête de 8 octets, décodée, sans message. */
export function syntheticBox(kind: string, path: number[], offset: number, size: number, over: Partial<BoxView> = {}): BoxView {
  return {
    path,
    kind,
    name: NAMES[kind] ?? null,
    known: "decoded",
    offset,
    size,
    header_len: 8,
    has_children: ["moof", "traf", "moov", "trak", "mdia", "minf", "stbl"].includes(kind),
    state: "ok",
    encrypted: false,
    note: null,
    led: null,
    ...over,
  };
}

export const page = (boxes: BoxView[], truncated = false): BoxPage => ({ boxes, truncated });

/** Premier niveau du segment 3 d'une variante CMAF (offsets dans le segment). */
export function segmentTop(led: Severity | null = "error"): BoxPage {
  return page([
    syntheticBox("styp", [0], 0, 24),
    syntheticBox("emsg", [1], 24, 72),
    syntheticBox("moof", [2], 96, 1_373, { led }),
    syntheticBox("mdat", [3], 1_469, 1_466_880),
  ]);
}

export function moofChildren(led: Severity | null = "error"): BoxPage {
  return page([
    syntheticBox("mfhd", [2, 0], 104, 16, { note: { id: "box-note-sequence", params: [["sequence", { type: "uint", value: 1243 }]] } }),
    syntheticBox("traf", [2, 1], 120, 1_349, { led, encrypted: true, note: { id: "box-note-track", params: [["id", { type: "uint", value: 1 }]] } }),
  ]);
}

export function trafChildren(led: Severity | null = "error"): BoxPage {
  return page([
    syntheticBox("tfhd", [2, 1, 0], 128, 28),
    syntheticBox("tfdt", [2, 1, 1], 156, 20, { led }),
    syntheticBox("trun", [2, 1, 2], 176, 788, { note: { id: "box-note-samples", params: [["count", { type: "uint", value: 450 }]] } }),
  ]);
}

/** Détail d'une boîte décodée, sans champ. */
export function syntheticDetail(kind: string, offset: number, size: number, over: Partial<BoxDetail> = {}): BoxDetail {
  return {
    kind,
    name: NAMES[kind] ?? null,
    spec: "ISO/IEC 14496-12 § 8.8",
    known: "decoded",
    state: "ok",
    offset,
    size,
    header_len: 8,
    large: false,
    version: 0,
    flags: 0,
    fields: [],
    entries: null,
    events: [],
    message: null,
    ...over,
  };
}

/** `trun` de `total` échantillons : page `from..from + count` (taille, flags). */
export function trunDetail(from: number, count: number, total = 450): BoxDetail {
  const n = Math.max(0, Math.min(count, total - from));
  return syntheticDetail("trun", 176, 788, {
    version: 1,
    flags: 0x0f01,
    fields: [{ name: "sample_count", value: { type: "uint", value: total }, note: null, led: null }],
    entries: {
      total,
      from,
      columns: ["sample_size", "sample_flags"],
      rows: Array.from({ length: n }, (_, k) => [
        { type: "uint", value: 30_000 + from + k },
        { type: "uint", value: from + k === 0 ? 0x0200_0000 : 0x0101_0000 },
      ]),
    },
  });
}

/** Bloc de la carte des boîtes (G1) : décodé, sans message ni événement. */
export function syntheticMapBlock(kind: string, path: number[], offset: number, size: number, over: Partial<BoxMapBlock> = {}): BoxMapBlock {
  return { path, kind, offset, size, known: "decoded", led: null, events: 0, ...over };
}
