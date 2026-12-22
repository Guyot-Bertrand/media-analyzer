// Données OTT synthétiques des vues Segments et Variantes : segments, événements, synthèse des
// variantes (4 variantes dont une injoignable, 2 rendus audio) et alignement des segments.
import type { AlignmentPage, EventView, SegmentView, VariantsSummary } from "@contract";

/** Segment synthétique de rang `i` (URI avec identifiants : ils ne doivent jamais apparaître). */
export function syntheticSegment(i: number, over: Partial<SegmentView> = {}): SegmentView {
  return {
    index: i,
    seq: 400 + i,
    uri: `https://user:secret@cdn.example/live/1080p/seg_${400 + i}.ts`,
    reconstructed: false,
    start_s: i * 6,
    duration_s: 6,
    measured: false,
    size: 1_000_000,
    state: "read",
    error: null,
    led: "ok",
    errors: 0,
    warnings: 0,
    events: 0,
    first_frame: i * 150,
    marks: [],
    ...over,
  };
}

/** Événement synthétique : d'octets (frame connue) ou de manifeste (ni image ni octet). */
export function syntheticEvent(seq: number, manifest = false): EventView {
  return manifest
    ? {
        seq,
        kind: "hls_date_range",
        source: { type: "manifest", line: 16 },
        segment: 3,
        frame: null,
        time_s: 18,
        duration_s: 18,
        scheme: "SCTE35-OUT",
        value: null,
        id: "ad-1",
        payload_hex: "FC 30 25",
        placed: true,
      }
    : {
        seq,
        kind: "id3",
        source: { type: "bytes", offset: 188 * seq, track: 0x0102 },
        segment: Math.floor(seq / 10),
        frame: seq * 15,
        time_s: seq * 0.6,
        duration_s: null,
        scheme: "ID3v2.4 TXXX",
        value: null,
        id: null,
        payload_hex: "49 44 33 04",
        placed: true,
      };
}

/** Synthèse : 4 variantes (la 360p injoignable) et 2 rendus audio. */
export function syntheticVariantsSummary(): VariantsSummary {
  const v = (variant: number, label: string, over: Partial<VariantsSummary["variants"][number]> = {}) => ({
    variant,
    label,
    bandwidth: 6_000_000 / (variant + 1),
    resolution: [1920, 1080] as [number, number],
    codecs: "avc1.640028",
    segments: 10,
    listed_s: 60,
    led: "ok" as const,
    errors: 0,
    warnings: 0,
    encrypted: false,
    error: null,
    analyzed: false,
    misaligned: 0,
    ...over,
  });
  return {
    variants: [
      v(0, "1080p", { analyzed: true }),
      v(1, "720p", { misaligned: 1, led: "error", errors: 1 }),
      v(2, "540p"),
      v(3, "360p", { error: "404", led: "error" }),
    ],
    renditions: [
      { rendition: 0, kind: "audio", name: "aud", language: "fra", group_id: "aud", led: "ok", analyzed: false },
      { rendition: 1, kind: "audio", name: "aud", language: "eng", group_id: "aud", led: "ok", analyzed: false },
    ],
    tolerance_ms: 0,
  };
}

/** Alignement : 3 colonnes (1080p de base, 720p, 540p), séquence 418 de la 720p décalée de 40 ms. */
export function syntheticAlignmentPage(): AlignmentPage {
  const rows = Array.from({ length: 10 }, (_, k) => {
    const seq = 412 + k;
    const off = seq === 418 ? 40 : 0;
    return {
      seq,
      reconstructed: false,
      starts_s: [seq * 6, seq * 6 + off / 1000, seq * 6],
      offsets_ms: [0, off, 0],
      out_of_tolerance: [false, off > 0, false],
    };
  });
  return { variants: [0, 1, 2], shared: [[], [], []], base: 0, total: rows.length, rows, tolerance_ms: 0 };
}
