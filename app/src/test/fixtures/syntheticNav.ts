// Moteur factice de la navigation (vignettes, boutons, « Aller à », repères et erreurs) : piste
// synthétique de 25 images en GOP fermé de 12 (I en 0, 12 et 24 ; P toutes les 3 images ; B sinon ;
// ordre de décodage = présentation), RAP IDR sur les I. Pas des données du corpus ni des maquettes.
import type {
  ApiError,
  FrameItem,
  NavMode,
  NavTarget,
  PictureKind,
  ReportRow,
  Severity,
} from "@contract";
import { FakeTransport } from "../fakeTransport";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";

export const SYNTHETIC_NAV_FRAMES = 25;

function picture(pres: number): PictureKind {
  if (pres % 12 === 0) return "I";
  return pres % 3 === 0 ? "P" : "B";
}

/** Image `pres` de la piste synthétique ; PTS du flux décalé de 129 600 (≠ instant de l'index). */
export function syntheticFrameItem(pres: number, over: Partial<FrameItem> = {}): FrameItem {
  const pic = picture(pres);
  return {
    pres_idx: pres,
    decode_idx: pres,
    picture: pic,
    rap: pic === "I" ? { type: "idr" } : { type: "none" },
    leading: "none",
    param_sets: pic === "I" ? ["aud", "vps", "sps", "pps", "sei"] : ["aud"],
    offset: 564 + pres * 18_800,
    packet: 3 + pres * 100,
    pts: 129_600 + pres * 1_800,
    dts: 126_000 + pres * 1_800,
    pts_estimated: false,
    size: 10_000,
    damaged: false,
    fields: 1,
    decodable: true,
    ...over,
  };
}

function inMode(mode: NavMode, pres: number): boolean {
  if (mode === "all") return true;
  return picture(pres) === "I";
}

const frame = (pres_idx: number): NavTarget => ({ type: "frame", pres_idx });
const none: NavTarget = { type: "none" };

/** Message d'erreur ou d'avertissement synthétique situé sur l'image `pres`. */
export function syntheticIssueRow(seq: number, pres: number, severity: Severity = "error"): ReportRow {
  return {
    seq,
    run: 1,
    severity,
    family: "tr101290",
    sub_family: "1",
    indicator: "1.4",
    tr_priority: "p1",
    frame: { video: SYNTHETIC_VIDEO, decode_idx: pres, pres_idx: pres },
    offset: 564 + pres * 18_800,
    description: { id: "tr-cc-duplicate", params: [["cc", { type: "int", value: 3 }]] },
    pid: SYNTHETIC_VIDEO,
    packet: 3 + pres * 100,
    program: 1,
    arrival: null,
    cause: null,
  };
}

export interface SyntheticNav {
  transport: FakeTransport;
  /** Ensembles de vignettes demandés (`request_thumbnails`). */
  thumbnailRequests: number[][];
  /** Images demandées par `goto_frame`. */
  gotos: number[];
}

/**
 * Moteur factice : `frames_window`, `nav_targets`, `goto_frame`, `request_thumbnails` (tickets
 * 1000 + image, sans issue émise), `report_page` (`rows`), `report_target` (image du message).
 * `items` modifie une image de la fenêtre ; `framesError`, `thumbnailsError` : refus du moteur.
 */
export function syntheticNavEngine(
  o: {
    rows?: ReportRow[];
    items?: (item: FrameItem) => FrameItem;
    framesError?: ApiError;
    thumbnailsError?: ApiError;
    /** Retient la réponse de `nav_targets` jusqu'à la résolution de la promesse rendue. */
    targetsGate?: () => Promise<void>;
    /** Refus de `nav_targets` quand elle rend une erreur (appelée à chaque demande). */
    targetsError?: () => ApiError | null;
    /** `report_target` répond « pas d'image » (`null`). */
    reportTargetNone?: boolean;
    /** Retient la réponse de `goto_frame` (une promesse par demande). */
    gotoGate?: () => Promise<void>;
    /** Réponse de `goto_frame` (par défaut : l'image si elle est dans la piste, sinon aucune). */
    gotoAnswer?: (presIdx: number) => NavTarget;
  } = {},
): SyntheticNav {
  const transport = new FakeTransport();
  const thumbnailRequests: number[][] = [];
  const gotos: number[] = [];
  const rows = o.rows ?? [];
  const n = SYNTHETIC_NAV_FRAMES;
  transport.on("frames_window", (r) => {
    if (o.framesError !== undefined) return o.framesError;
    const items: FrameItem[] = [];
    for (let p = r.pres_idx; p < n && items.length < r.count; p++) {
      if (inMode(r.mode, p)) items.push((o.items ?? ((i) => i))(syntheticFrameItem(p)));
    }
    return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: n, items } };
  });
  transport.on("nav_targets", async (r) => {
    await o.targetsGate?.();
    const refused = o.targetsError?.() ?? null;
    if (refused !== null) return refused;
    const p = r.pres_idx;
    const prevIn = (pred: (q: number) => boolean): NavTarget => {
      for (let q = p - 1; q >= 0; q--) if (pred(q)) return frame(q);
      return none;
    };
    const nextIn = (pred: (q: number) => boolean): NavTarget => {
      for (let q = p + 1; q < n; q++) if (pred(q)) return frame(q);
      return none;
    };
    const intra = (q: number): boolean => picture(q) === "I";
    return {
      session: r.session,
      value: {
        video: r.video,
        pres_idx: p,
        mode: r.mode,
        first: frame(0),
        prev_intra: prevIn(intra),
        prev: prevIn((q) => inMode(r.mode, q)),
        next: nextIn((q) => inMode(r.mode, q)),
        next_intra: nextIn(intra),
        last: frame(n - 1),
      },
    };
  });
  transport.on("goto_frame", async (r) => {
    gotos.push(r.pres_idx);
    await o.gotoGate?.();
    return {
      session: r.session,
      value: { video: r.video, pres_idx: r.pres_idx, target: o.gotoAnswer?.(r.pres_idx) ?? (r.pres_idx < n ? frame(r.pres_idx) : none) },
    };
  });
  transport.on("request_thumbnails", (r) => {
    thumbnailRequests.push([...(r.pres_idx ?? [])]);
    if (o.thumbnailsError !== undefined) return o.thumbnailsError;
    return { session: r.session, value: { tickets: (r.pres_idx ?? []).map((p) => 1000 + p) } };
  });
  transport.on("report_page", (r) => {
    const after = r.from.type === "after" ? r.from.seq : -1;
    const page = rows.filter((row) => row.seq > after).slice(0, r.limit);
    return { type: "ready", session: r.session, value: { rows: page, total: rows.length, first_row: null, runs: [0, 1] } };
  });
  transport.on("report_target", (r) => ({
    type: "ready",
    session: r.session,
    value: o.reportTargetNone === true ? null : (rows.find((row) => row.seq === r.seq)?.frame ?? null),
  }));
  return { transport, thumbnailRequests, gotos };
}
