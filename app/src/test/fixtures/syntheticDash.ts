// MPD synthétique (M8d) : l'arbre et la synthèse tels que le moteur les rend pour la maquette
// `StructureTree` `source="dash"` (deux Period, cinq Representations vidéo, un rendu audio, des
// sous-titres stpp, un EventStream SCTE-35).
import type { AlignmentPage, ComputedPage, DashRepInfo, ManifestLine, ManifestText, NodeState, SegmentPage, SegmentView, Structure, StructureNode, VariantsSummary } from "@contract";
import { manifestLine, syntheticSegment } from "./syntheticOtt";
import { ottVariant } from "./syntheticTree";

type Kind = StructureNode["kind"];
type SetKind = Extract<Kind, { type: "adaptation_set" }>;
type ManifestKind = Extract<Kind, { type: "manifest" }>;

export function dashNode(id: string, kind: Kind, children: StructureNode[] = [], state: NodeState = "ok"): StructureNode {
  return { id, kind, state, errors: 0, warnings: 0, children };
}

export function dashRep(period: number, aset: number, rep_id: string, over: Partial<DashRepInfo> = {}): DashRepInfo {
  return { period, aset, rep_id, segments: 58, origin: "computed", index_pending: false, bandwidth: 6_000_000, protected: false, ...over };
}

const VIDEOS: readonly [id: string, period: number, bandwidth: number, resolution: [number, number]][] = [
  ["v1080", 0, 6_000_000, [1920, 1080]],
  ["v720", 0, 3_000_000, [1280, 720]],
  ["v540", 0, 1_500_000, [960, 540]],
  ["v1080-b", 1, 6_000_000, [1920, 1080]],
  ["v720-b", 1, 3_000_000, [1280, 720]],
];

export interface DashOptions {
  live?: boolean;
  /** Representation vidéo analysée (rang de variante). */
  analyzed?: number | null;
  audioAnalyzed?: boolean;
  /** Ensembles vidéo et audio de la 1re Period protégés. */
  protected?: boolean;
  /** Ce que toutes les Representations disent de leurs segments. */
  rep?: Partial<DashRepInfo>;
  children?: StructureNode[];
  variant?: Partial<Extract<Kind, { type: "variant" }>>;
}

export function syntheticDashTree(o: DashOptions = {}): Structure {
  const live = o.live ?? true;
  const prot = o.protected ?? false;
  const video = (period: number): StructureNode[] =>
    VIDEOS.flatMap(([id, p, bandwidth, resolution], n) =>
      p !== period
        ? []
        : [
            ottVariant(
              n,
              {
                bandwidth,
                resolution,
                codecs: "avc1",
                analyzed: o.analyzed === n,
                encrypted: prot && period === 0,
                dash: dashRep(period, 0, id, { bandwidth, protected: prot && period === 0, ...o.rep }),
                ...o.variant,
              },
              "ok",
              o.analyzed === n ? (o.children ?? []) : [],
            ),
          ],
    );
  const set = (period: number, aset: number, over: Partial<SetKind>): SetKind => ({
    type: "adaptation_set",
    period,
    aset,
    content: "video",
    codecs: "avc1",
    addressing: "template_timeline",
    lang: null,
    protected: prot && period === 0,
    ...over,
  });
  const audio = dashNode("rendition:0", {
    type: "rendition",
    rendition: 0,
    kind: "audio",
    language: "fra",
    name: "a-fra",
    analyzed: o.audioAnalyzed ?? false,
    dash: dashRep(0, 1, "a-fra", { bandwidth: 128_000, protected: prot, ...o.rep }),
  });
  const manifest: ManifestKind = { type: "manifest", format: "dash", live, encrypted: prot, periods: 2 };
  return {
    generation: 1,
    root: dashNode("manifest", manifest, [
      dashNode("period:0", { type: "period", period: 0, id: "p0", start_s: 0, duration_s: 348 }, [
        dashNode("aset:0:0", set(0, 0, {}), video(0)),
        dashNode("aset:0:1", set(0, 1, { content: "audio", codecs: "mp4a.40.2", lang: "fra", addressing: "template_number" }), [audio]),
        dashNode("aset:0:2", set(0, 2, { content: "text", codecs: "stpp", lang: "fra", addressing: "list", protected: false }), [
          dashNode("rep:0:2:0", { type: "dash_representation", period: 0, aset: 2, rep_id: "st-fra", bandwidth: 8_000, codecs: "stpp" }),
        ]),
        dashNode("events:0:0", { type: "event_stream", period: 0, stream: 0, scheme: "urn:scte:scte35:2014:xml+bin", events: 2 }),
      ]),
      dashNode("period:1", { type: "period", period: 1, id: "p1", start_s: 348, duration_s: live ? null : 60.5 }, [
        dashNode("aset:1:0", set(1, 0, {}), video(1)),
      ]),
    ]),
  };
}

/** Synthèse du même MPD (`variants`). */
export function syntheticDashSummary(o: { rep?: Partial<DashRepInfo>; analyzed?: number } = {}): VariantsSummary {
  return {
    format: "dash",
    tolerance_ms: 0,
    variants: VIDEOS.map(([id, period, bandwidth, resolution], variant) => ({
      variant,
      label: `${resolution[0]}x${resolution[1]}`,
      bandwidth,
      resolution,
      codecs: "avc1",
      segments: 58,
      listed_s: 348,
      led: "ok",
      errors: 0,
      warnings: 0,
      encrypted: false,
      error: null,
      analyzed: o.analyzed === variant,
      misaligned: 0,
      dash: dashRep(period, 0, id, { bandwidth, ...o.rep }),
    })),
    renditions: [
      {
        rendition: 0,
        kind: "audio",
        name: "a-fra",
        language: "fra",
        group_id: "1",
        led: "ok",
        analyzed: false,
        dash: dashRep(0, 1, "a-fra", { bandwidth: 128_000, ...o.rep }),
      },
    ],
    periods: [
      { period: 0, id: "p0", start_s: 0, duration_s: 348 },
      { period: 1, id: "p1", start_s: 348, duration_s: null },
    ],
    sets: [
      { period: 0, aset: 0, content: "video", codecs: "avc1", addressing: "template_timeline", lang: null, protected: false },
      { period: 0, aset: 1, content: "audio", codecs: "mp4a.40.2", addressing: "template_number", lang: "fra", protected: false },
      { period: 0, aset: 2, content: "text", codecs: "stpp", addressing: "list", lang: "fra", protected: false },
      { period: 1, aset: 0, content: "video", codecs: "avc1", addressing: "template_timeline", lang: null, protected: false },
    ],
  };
}

/** Rang de la clé `seq` d'un segment d'un MPD : Period dans les 32 bits hauts. */
export const DASH_KEY = 2 ** 32;

/** Segment calculé de rang `rank` dans la Period `period`, à la ligne `index` de la table. */
export function dashSegment(index: number, period: number, rank: number, over: Partial<SegmentView> = {}): SegmentView {
  return syntheticSegment(index, {
    seq: period * DASH_KEY + rank,
    uri: `https://user:secret@demo-host/p${period}/seg-0-${rank + 1}.m4s`,
    start_s: index * 2,
    duration_s: 2,
    origin: "computed",
    period,
    number: rank + 1,
    time: rank * 25_600,
    marks: index > 0 && rank === 0 ? ["init_change", "period_change"] : [],
    ...over,
  });
}

/** Table de `counts[p]` segments calculés par Period, avec le compte que le moteur en rend. */
export function dashSegmentPage(counts: readonly number[], over: (r: SegmentView) => Partial<SegmentView> = () => ({})): SegmentPage {
  const rows: SegmentView[] = [];
  counts.forEach((n, period) => {
    for (let rank = 0; rank < n; rank++) {
      const r = dashSegment(rows.length, period, rank);
      rows.push({ ...r, ...over(r) });
    }
  });
  return {
    total: rows.length,
    rows,
    tallies: counts.flatMap((count, period) =>
      count === 0 ? [] : [{ period, origin: "computed" as const, count, numbers: [1, count] as [number, number], times: [0, (count - 1) * 25_600] as [number, number] }],
    ),
  };
}

/**
 * Alignement de `syntheticDashSummary` : `v1080` (base), `v720` et `v540` sur 6 segments de la
 * Period 0 (numéros 1 à 6), `v1080-b` (base) et `v720-b` sur 5 de la Period 1. Le segment 4 de
 * `v720` commence 80 ms trop tard ; le segment 2 de `v540` n'est pas mesuré.
 */
export function syntheticDashAlignment(): AlignmentPage {
  const variants = [0, 1, 2, 3, 4];
  const rows: AlignmentPage["rows"] = [6, 5].flatMap((n, period) =>
    Array.from({ length: n }, (_, rank) => {
      const start = period * 12 + rank * 2;
      const own = (v: number): boolean => (v < 3 ? 0 : 1) === period && !(v === 2 && rank === 1);
      const late = (v: number): number => (v === 1 && rank === 3 ? 80 : 0);
      return {
        seq: period * DASH_KEY + rank,
        reconstructed: false,
        starts_s: variants.map((v) => (own(v) ? start + late(v) / 1000 : null)),
        offsets_ms: variants.map((v) => (own(v) ? late(v) : null)),
        out_of_tolerance: variants.map((v) => own(v) && late(v) > 0),
        period,
        number: rank + 1,
        time: rank * 25_600,
        places: variants.map((v) => ((v < 3 ? 0 : 1) === period ? { number: rank + 1, time: rank * 25_600 } : null)),
      };
    }),
  );
  return { variants, shared: variants.map(() => []), base: 0, bases: [0, 0, 0, 3, 3], total: rows.length, rows, tolerance_ms: 40 };
}

/**
 * Une Period, deux AdaptationSet vidéo : `v1080` (seule) et ses 6 segments de 2 s numérotés de 1 ;
 * `v720` (base) et `v540`, 3 segments de 4 s numérotés de 10 (`v720`) et de 100 (`v540`). Le segment
 * 101 de `v540` commence 80 ms trop tard ; le segment 12 de `v720` n'est pas mesuré.
 */
export function syntheticTwoSets(): { summary: VariantsSummary; alignment: AlignmentPage } {
  const summary = syntheticDashSummary();
  const video = summary.sets?.[0];
  if (video === undefined) throw new Error("AdaptationSet vidéo attendu");
  summary.variants = summary.variants.slice(0, 3).map((v) => (v.dash == null ? v : { ...v, dash: { ...v.dash, aset: v.variant === 0 ? 0 : 3 } }));
  summary.periods = summary.periods?.slice(0, 1) ?? null;
  summary.sets = [video, { ...video, aset: 3 }];
  const rows = Array.from({ length: 6 }, (_, rank) => {
    const long = rank < 3;
    const gone = rank === 2;
    const late = rank === 1;
    return {
      seq: rank,
      reconstructed: false,
      starts_s: [rank * 2, long && !gone ? rank * 4 : null, long ? rank * 4 + (late ? 0.08 : 0) : null],
      offsets_ms: [0, long && !gone ? 0 : null, long && !gone ? (late ? 80 : 0) : null],
      out_of_tolerance: [false, false, late],
      period: 0,
      number: rank + 1,
      time: rank * 25_600,
      places: [{ number: rank + 1, time: rank * 25_600 }, long ? { number: 10 + rank, time: rank * 4000 } : null, long ? { number: 100 + rank, time: rank * 4000 } : null],
    };
  });
  return { summary, alignment: { variants: [0, 1, 2], shared: [[], [], []], base: 0, bases: [0, 1, 1], total: 6, rows, tolerance_ms: 40 } };
}

/** Durée (`S@d`) d'un segment de 2 s au timescale 12 800. */
const TICKS = 25_600;

/**
 * MPD calqué sur `dash_template_time` (tabulations, attributs de `MPD` sur plusieurs lignes) :
 * Period 0, `v1080` et `v720` (SegmentTimeline de `segments` segments), Period 1, `v1080-b`.
 */
export function syntheticMpdSource(segments = 1800): string {
  const rep = (id: string, height: number): string[] => [
    `\t\t\t<Representation id="${id}" mimeType="video/mp4" codecs="avc1.64001e" height="${height}">`,
    '\t\t\t\t<SegmentTemplate timescale="12800" media="seg-$RepresentationID$-$Time$.m4s" startNumber="1">',
    "\t\t\t\t\t<SegmentTimeline>",
    `\t\t\t\t\t\t<S t="0" d="${TICKS}" r="${segments - 1}" />`,
    "\t\t\t\t\t</SegmentTimeline>",
    "\t\t\t\t</SegmentTemplate>",
    "\t\t\t</Representation>",
  ];
  const period = (id: string, start: string, reps: string[]): string[] => [
    `\t<Period id="${id}" start="${start}">`,
    '\t\t<AdaptationSet id="0" contentType="video">',
    ...reps,
    "\t\t</AdaptationSet>",
    "\t</Period>",
  ];
  return [
    '<?xml version="1.0" encoding="utf-8"?>',
    '<MPD xmlns="urn:mpeg:dash:schema:mpd:2011"',
    '\tprofiles="urn:mpeg:dash:profile:isoff-live:2011"',
    '\ttype="static" minBufferTime="PT4.0S">',
    "\t<BaseURL>https://user:secret@demo-host/vod/?tok=a&amp;b</BaseURL>",
    ...period("p0", "PT0S", [...rep("v1080", 1080), ...rep("v720", 720)]),
    ...period("p1", "PT3600S", rep("v1080-b", 1080)),
    "</MPD>",
  ].join("\n");
}

/** Ligne (à partir de 1) de la `nth` ligne de `source` qui contient `needle`. */
export function mpdLine(source: string, needle: string, nth = 0): number {
  const at = source.split("\n").flatMap((l, i) => (l.includes(needle) ? [i + 1] : []))[nth];
  if (at === undefined) throw new Error(`« ${needle} » absent du MPD`);
  return at;
}

/** Texte du MPD `source` comme le moteur le rend : une ligne par élément, fin de bloc à la même indentation. */
export function syntheticMpdText(source: string, over: Record<number, Partial<ManifestLine>> = {}): ManifestText {
  const lines = source.split("\n");
  return {
    uri: "https://demo-host/vod/manifest.mpd",
    lines: lines.map((text, i) => {
      const open = /^(\t*)<([A-Za-z]+)/.exec(text);
      const end = open === null || text.includes("/>") ? -1 : lines.findIndex((l, k) => k > i && l.startsWith(`${open[1] ?? ""}</${open[2] ?? ""}>`));
      return manifestLine(i + 1, text, {
        ...(open === null ? {} : { path: `element:${i + 1}` }),
        ...(end < 0 ? {} : { fold_end: end + 1 }),
        ...over[i + 1],
      });
    }),
  };
}

/** Page de segments calculés : `total` segments de 2 s sous `anchor_line`, début `start` dans la présentation. */
export function computedPage(
  r: { from: number; count: number },
  o: { anchor_line: number; total: number; rep?: string; start?: number; capped?: boolean; skip?: (rank: number) => boolean },
): ComputedPage {
  const rows: ComputedPage["rows"] = [];
  for (let rank = r.from; rank < Math.min(o.total, r.from + r.count); rank++) {
    if (o.skip?.(rank) === true) continue;
    rows.push({
      rank,
      number: rank + 1,
      time: rank * TICKS,
      uri: `https://user:secret@demo-host/vod/seg-${o.rep ?? "v1080"}-${rank * TICKS}.m4s`,
      start_s: (o.start ?? 0) + rank * 2,
      duration_s: 2,
    });
  }
  return { anchor_line: o.anchor_line, total: o.total, capped: o.capped ?? false, rows };
}
