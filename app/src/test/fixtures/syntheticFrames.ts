// Images et données d'image synthétiques des tests de la vue Vidéo : mire de valeurs connues dans
// les quatre dispositions de plans du contrat (strides avec bourrage), descripteur d'image rendue,
// données d'une image HEVC à 4 tranches et 8 tiles. Pas des données du corpus ni des maquettes.
import type { ColorMatrixName, FrameData, FrameDescriptor, PixelLayoutName, PlaneDesc, ViewRect } from "@contract";
import type { Planes } from "../../video/pixels";

export const SYNTHETIC_TICKET = 7;

/** Luma de la mire au pixel de sortie `(x, y)`, en 10 bits (64 à 939, voisins tous distincts). */
export function syntheticMireY(x: number, y: number): number {
  return 64 + ((x * 37 + y * 11) % 876);
}

/** Cb de la mire à l'échantillon de chroma `(cx, cy)`, en 10 bits. */
export function syntheticMireU(cx: number, cy: number): number {
  return 128 + ((cx * 29 + cy * 13) % 768);
}

/** Cr de la mire à l'échantillon de chroma `(cx, cy)`, en 10 bits. */
export function syntheticMireV(cx: number, cy: number): number {
  return 896 - ((cx * 17 + cy * 23) % 768);
}

/** Valeur de la mire dans la profondeur de la disposition (8 bits : 10 bits / 4). */
export function syntheticAtDepth(v10: number, layout: PixelLayoutName): number {
  return layout === "planar8" || layout === "semi_planar8" ? v10 >> 2 : v10;
}

/** Bourrage ajouté au bout de chaque ligne (octets), pour vérifier la lecture des strides. */
const PAD = 6;

/**
 * Mire `outW × outH` dans la disposition `layout`, rendue de la région `region` d'une image
 * `full` (par défaut : l'image entière, sans réduction), en matrice `matrix` et plage `full_range`
 * (par défaut : BT.709, plage limitée).
 */
export function syntheticPlanes(
  layout: PixelLayoutName,
  outW: number,
  outH: number,
  o: {
    region?: ViewRect;
    full?: { width: number; height: number };
    pres_idx?: number;
    decode_idx?: number;
    matrix?: ColorMatrixName;
    full_range?: boolean;
  } = {},
): Planes {
  const wide = layout === "planar10" || layout === "semi_planar10";
  const semi = layout === "semi_planar8" || layout === "semi_planar10";
  const msb = layout === "semi_planar10";
  const bps = wide ? 2 : 1;
  const cw = Math.ceil(outW / 2);
  const ch = Math.ceil(outH / 2);
  const shapes: { w: number; h: number; comps: number }[] = semi
    ? [
        { w: outW, h: outH, comps: 1 },
        { w: cw, h: ch, comps: 2 },
      ]
    : [
        { w: outW, h: outH, comps: 1 },
        { w: cw, h: ch, comps: 1 },
        { w: cw, h: ch, comps: 1 },
      ];
  const planes: PlaneDesc[] = [];
  let offset = 0;
  for (const s of shapes) {
    const stride = s.w * s.comps * bps + PAD * bps;
    const len = stride * s.h;
    planes.push({ width: s.w, height: s.h, stride, offset, len });
    offset += len;
  }
  const bytes = new ArrayBuffer(offset);
  const view = new DataView(bytes);
  const put = (pos: number, v10: number): void => {
    const v = syntheticAtDepth(v10, layout);
    if (!wide) view.setUint8(pos, v);
    else view.setUint16(pos, msb ? v << 6 : v, true);
  };
  const [py, pc, pv] = planes;
  if (py === undefined || pc === undefined) throw new Error("plans absents");
  for (let y = 0; y < outH; y++) {
    for (let x = 0; x < outW; x++) put(py.offset + y * py.stride + x * bps, syntheticMireY(x, y));
  }
  for (let y = 0; y < ch; y++) {
    for (let x = 0; x < cw; x++) {
      if (semi) {
        put(pc.offset + y * pc.stride + 2 * x * bps, syntheticMireU(x, y));
        put(pc.offset + y * pc.stride + (2 * x + 1) * bps, syntheticMireV(x, y));
      } else if (pv !== undefined) {
        put(pc.offset + y * pc.stride + x * bps, syntheticMireU(x, y));
        put(pv.offset + y * pv.stride + x * bps, syntheticMireV(x, y));
      }
    }
  }
  const full = o.full ?? { width: outW, height: outH };
  const region = o.region ?? { x: 0, y: 0, width: full.width, height: full.height };
  const descriptor: FrameDescriptor = {
    ticket: SYNTHETIC_TICKET,
    video: 0x0100,
    pres_idx: o.pres_idx ?? 0,
    decode_idx: o.decode_idx ?? 0,
    full_width: full.width,
    full_height: full.height,
    region,
    out_width: outW,
    out_height: outH,
    layout,
    planes,
    byte_len: offset,
    corrupt: false,
    mode: "software",
    matrix: o.matrix ?? "bt709",
    full_range: o.full_range ?? false,
  };
  return { descriptor, bytes };
}

/**
 * Données d'une image HEVC 512 × 256 (CTB de 64, 8 × 4 CTB) : 4 tranches, une par ligne de CTB
 * (S0 à S3), et 4 × 2 tiles de 2 × 2 CTB (T0 à T7).
 */
export function syntheticGridFrameData(decode_idx = 0): FrameData {
  return {
    video: 0x0100,
    entry: { decode_idx, pres_idx: decode_idx, time: 0, picture: "I", rap: { type: "idr" }, leading: "none" },
    size: 4096,
    poc: 0,
    pic: {
      picture: "I",
      nal_unit_type: 19,
      nal_unit_name: "IDR_W_RADL",
      temporal_reference: null,
      structure: "frame",
      scan: "progressive",
      slices: 4,
      tiles: 8,
      param_sets: [],
      timecode: null,
      afd: null,
    },
    sequence: null,
    grids: [
      {
        block: 64,
        width_blocks: 8,
        height_blocks: 4,
        structure: "frame",
        shape: "runs",
        slices: [0, 1, 2, 3].map((i) => ({
          index: i,
          first_block: i * 8,
          picture: "I" as const,
          dependent_segments: 0,
          slice_group: null,
          runs: [{ y: i, x0: 0, x1: 8 }],
        })),
      },
    ],
    tiles: { ctb_size: 64, col_bd: [0, 2, 4, 6, 8], row_bd: [0, 2, 4], width: 512, height: 256 },
  };
}

/**
 * Région et sortie rendues par le moteur pour une demande (`Viewport::normalized` de
 * `ma-decode`) : région bornée à l'image et alignée sur le pair (origine vers le bas, fin vers le
 * haut), sortie bornée à la région. Pour les faux moteurs.
 */
export function syntheticNormalized(
  region: ViewRect | null,
  outW: number,
  outH: number,
  full: { width: number; height: number },
): { region: ViewRect; out_width: number; out_height: number } {
  const r = region ?? { x: 0, y: 0, width: full.width, height: full.height };
  const x0 = Math.min(r.x, full.width) & ~1;
  const y0 = Math.min(r.y, full.height) & ~1;
  const x1e = Math.min(r.x + r.width, full.width);
  const y1e = Math.min(r.y + r.height, full.height);
  const x1 = Math.min(full.width, x1e + (x1e & 1));
  const y1 = Math.min(full.height, y1e + (y1e & 1));
  const n = { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
  return { region: n, out_width: Math.min(outW, n.width), out_height: Math.min(outH, n.height) };
}
