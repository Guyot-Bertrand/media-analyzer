// MPD synthétique (M8d) : l'arbre et la synthèse tels que le moteur les rend pour la maquette
// `StructureTree` `source="dash"` (deux Period, cinq Representations vidéo, un rendu audio, des
// sous-titres stpp, un EventStream SCTE-35).
import type { DashRepInfo, NodeState, Structure, StructureNode, VariantsSummary } from "@contract";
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
