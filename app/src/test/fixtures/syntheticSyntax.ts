// Moteur factice de la vue Syntaxe : la piste synthétique de la navigation (`syntheticNav`), plus
// `syntax_frame` et `syntax_bytes`. Arbres de forme H.264 inventés pour les tests (pas des données
// du corpus ni des maquettes) : un SPS en vigueur (élément fautif portant deux règles au même bit,
// un octet d'émulation), une AU de quatre unités (AUD, tranche sans émulation, tranche avec un octet
// d'émulation avant son `slice_type`, SEI à arbre borné), et des variantes (unités omises, jeu non
// situé dans son image).
import type { ApiError, InterpView, MsgRef, NodeValue, Severity, SyntaxFrame, SyntaxNodeView, UnitTreeView } from "@contract";
import { syntheticNavEngine, type SyntheticNav } from "./syntheticNav";

interface Spec {
  name: string;
  bit: number;
  len: number;
  value?: NodeValue;
  interp?: InterpView;
  fault?: MsgRef;
  more?: MsgRef[];
  severity?: Severity;
  idx?: number[];
  kids?: Spec[];
}

const u = (value: number): NodeValue => ({ type: "u", value });
const name = (n: string): InterpView => ({ type: "name", name: n });
const rule = (id: string, clause: string, value: number): MsgRef => ({
  id,
  params: [
    ["clause", { type: "text", value: clause }],
    ["value", { type: "int", value }],
  ],
});

/** Nœuds aplatis (parent avant enfants, sous-arbre contigu). */
function flat(specs: Spec[]): SyntaxNodeView[] {
  const out: SyntaxNodeView[] = [];
  const walk = (s: Spec): void => {
    const at = out.length;
    out.push({
      name: s.name,
      idx: s.idx ?? [],
      bit_offset: s.bit,
      bit_len: s.len,
      value: s.kids === undefined ? (s.value ?? u(0)) : null,
      interp: s.interp ?? null,
      fault: s.fault ?? null,
      more_faults: s.more ?? [],
      severity: s.severity ?? (s.fault !== undefined ? "error" : null),
      children: [at + 1, at + 1],
    });
    for (const k of s.kids ?? []) walk(k);
    const node = out[at];
    if (node !== undefined) node.children = [at + 1, out.length];
  };
  for (const s of specs) walk(s);
  return out;
}

function tree(specs: Spec[], stream_len: number, emulation: number[] = [], over: Partial<UnitTreeView> = {}): UnitTreeView {
  return { nodes: flat(specs), end: "complete", stream_len, capped: false, emulation, ...over };
}

const header = (type: number, typeName: string): Spec => ({
  name: "nal_unit_header",
  bit: 0,
  len: 8,
  kids: [
    { name: "forbidden_zero_bit", bit: 0, len: 1, value: u(0) },
    { name: "nal_ref_idc", bit: 1, len: 2, value: u(3) },
    { name: "nal_unit_type", bit: 3, len: 5, value: u(type), interp: name(typeName) },
  ],
});

/** Message reformulé de `syn-trailing-bits` (valeur lue ou octets restants). */
export const SYNTHETIC_TRAILING = rule("syn-trailing-bits", "H.264 §7.3.2.11", 2);

/** SPS : `reserved_zero_2bits` fautif (deux règles au même bit), octet d'émulation en 3. */
export function syntheticSps(): UnitTreeView {
  return tree(
    [
      {
        name: "nal_unit",
        bit: 0,
        len: 48,
        kids: [
          header(7, "SPS"),
          {
            name: "seq_parameter_set_data",
            bit: 8,
            len: 40,
            kids: [
              { name: "profile_idc", bit: 8, len: 8, value: u(100), interp: name("High") },
              { name: "constraint_set0_flag", bit: 16, len: 1, value: { type: "flag", value: true } },
              {
                name: "reserved_zero_2bits",
                bit: 22,
                len: 2,
                value: u(3),
                fault: rule("syn-h264-sps-reserved-zero", "H.264 §7.4.2.1.1", 3),
                more: [rule("syn-h264-sps-id", "H.264 §7.4.2.1.1", 33)],
              },
              {
                name: "level_idc",
                bit: 24,
                len: 8,
                value: u(31),
                interp: {
                  type: "msg",
                  message: {
                    id: "syn-level",
                    params: [
                      ["major", { type: "int", value: 3 }],
                      ["minor", { type: "int", value: 1 }],
                    ],
                  },
                },
              },
              { name: "log2_max_pic_order_cnt_lsb_minus4", bit: 32, len: 3, value: u(2) },
              { name: "offset_for_ref_frame", idx: [1], bit: 35, len: 5, value: { type: "s", value: -4 } },
              { name: "rbsp_trailing_bits", bit: 40, len: 8, value: u(0x80), fault: SYNTHETIC_TRAILING, severity: "warning" },
            ],
          },
        ],
      },
    ],
    7,
    [3],
  );
}

/** Tranche : `slice_type` (3 bits) aux bits 9 à 11 ; `emulation` : octets d'émulation. */
export function syntheticSlice(emulation: number[], idr: boolean): UnitTreeView {
  return tree(
    [
      {
        name: "nal_unit",
        bit: 0,
        len: 48,
        kids: [
          header(idr ? 5 : 1, idr ? "IDR slice" : "non-IDR slice"),
          {
            name: "slice_header",
            bit: 8,
            len: 24,
            kids: [
              { name: "first_mb_in_slice", bit: 8, len: 1, value: u(0) },
              { name: "slice_type", bit: 9, len: 3, value: u(7), interp: name("I") },
              { name: "pic_parameter_set_id", bit: 12, len: 1, value: u(0) },
              { name: "pic_order_cnt_lsb", bit: 16, len: 8, value: u(196) },
              { name: "slice_qp_delta", bit: 24, len: 8, value: { type: "s", value: -4 } },
            ],
          },
          { name: "slice_data", bit: 32, len: 16, value: { type: "opaque" } },
        ],
      },
    ],
    6 + emulation.length,
    emulation,
  );
}

/** SEI dont l'arbre a atteint sa borne : suite en feuille `not_detailed_data`. */
function syntheticCappedSei(): UnitTreeView {
  return tree(
    [
      {
        name: "nal_unit",
        bit: 0,
        len: 32,
        kids: [header(6, "SEI"), { name: "sei_message", bit: 8, len: 24, kids: [{ name: "not_detailed_data", bit: 8, len: 24, value: { type: "opaque" } }] }],
      },
    ],
    4,
    [],
    { capped: true },
  );
}

/** Octets de l'AU (unités aux offsets 4, 12, 20, 32 ; SPS de l'image 0 à l'offset 40). */
export const SYNTHETIC_AU_OFFSETS = { aud: 4, slice: 12, sliceEmu: 20, sei: 32, sps: 40 } as const;

/** AUD ; `info` : son `primary_pic_type` porte une faute de gravité information. */
function syntheticAud(info: boolean): UnitTreeView {
  const field: Spec = { name: "primary_pic_type", bit: 8, len: 3, value: u(0) };
  if (info) Object.assign(field, { fault: rule("syn-trailing-bits", "H.264 §7.4.2.4", 0), severity: "info" });
  return tree([{ name: "nal_unit", bit: 0, len: 16, kids: [header(9, "AUD"), field] }], 2);
}

export function syntheticSyntaxFrame(
  decode_idx: number,
  video: number,
  o: { omitted?: number; unknownSps?: boolean; audInfo?: boolean } = {},
): SyntaxFrame {
  const unknown = o.unknownSps === true;
  return {
    video,
    decode_idx,
    pres_idx: decode_idx,
    damaged: false,
    interpretable: true,
    active: [
      {
        kind: "sps",
        id: 0,
        decode_idx: 0,
        offset: 564,
        offset_known: !unknown,
        trees: [{ offset: unknown ? null : SYNTHETIC_AU_OFFSETS.sps, tree: syntheticSps() }],
      },
    ],
    units: [
      { offset: SYNTHETIC_AU_OFFSETS.aud, unit_type: 9, tree: syntheticAud(o.audInfo === true) },
      { offset: SYNTHETIC_AU_OFFSETS.slice, unit_type: 5, tree: syntheticSlice([], true) },
      { offset: SYNTHETIC_AU_OFFSETS.sliceEmu, unit_type: 1, tree: syntheticSlice([1], false) },
      { offset: SYNTHETIC_AU_OFFSETS.sei, unit_type: 6, tree: syntheticCappedSei() },
    ],
    omitted: o.omitted ?? 0,
    size: 64,
  };
}

/** Octets de l'AU : 0..63, sauf l'octet d'émulation des unités (0x03). */
export function syntheticAuBytes(): ArrayBuffer {
  const b = new Uint8Array(64);
  for (let i = 0; i < b.length; i++) b[i] = (i * 37 + 11) & 0xff;
  // Octet d'émulation de la 2e tranche (position 1 de l'unité) et du SPS (position 3).
  b[SYNTHETIC_AU_OFFSETS.sliceEmu + 1] = 0x03;
  b[SYNTHETIC_AU_OFFSETS.sps + 3] = 0x03;
  // 2e octet des deux tranches (désemballé) : 0b0111_0000 → slice_type 7 aux bits 1 à 3.
  b[SYNTHETIC_AU_OFFSETS.slice + 1] = 0x70;
  b[SYNTHETIC_AU_OFFSETS.sliceEmu + 2] = 0x70;
  return b.buffer;
}

/**
 * Moteur factice : navigation, `syntax_frame` et `syntax_bytes` (`frameError` : refus du moteur ;
 * `bytes` : réponse de la n-ième lecture d'octets, à partir de 0, à la place des octets de l'AU).
 */
export function syntheticSyntaxEngine(
  o: {
    omitted?: number;
    unknownSps?: boolean;
    audInfo?: boolean;
    frameError?: ApiError;
    bytes?: (n: number) => ArrayBuffer | ApiError;
  } = {},
): SyntheticNav & {
  bytesRequests: unknown[];
  frameRequests: number[];
} {
  const nav = syntheticNavEngine();
  const bytesRequests: unknown[] = [];
  const frameRequests: number[] = [];
  nav.transport.on("syntax_frame", (r) => {
    frameRequests.push(r.decode_idx);
    if (o.frameError !== undefined) return o.frameError;
    return { type: "ready", session: r.session, value: syntheticSyntaxFrame(r.decode_idx, r.video, o) };
  });
  nav.transport.onBytes((_m, r) => {
    bytesRequests.push(r);
    return o.bytes === undefined ? syntheticAuBytes() : o.bytes(bytesRequests.length - 1);
  });
  return { ...nav, bytesRequests, frameRequests };
}
