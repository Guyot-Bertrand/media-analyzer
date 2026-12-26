// Présentation d'un MPD (UI.DASH.TREE.01), commune à l'arbre, à l'onglet Variantes et à la barre
// d'état : noms d'éléments et d'attributs de la norme (Period, AdaptationSet, Representation,
// jamais traduits), ce que le moteur dit de chacun, rien de plus (une valeur absente est omise).
import type { AddressingName, DashRepInfo, SetSummary, StructureNode } from "@contract";
import { formatInt } from "../../i18n/format";
import type { useT } from "../../i18n/I18nProvider";
import { NBSP } from "../SegmentsView/format";
import { bandwidthLabel } from "./tree";

type T = ReturnType<typeof useT>;
type Lang = "fr" | "en";

const ADDRESSING: Record<AddressingName, string> = {
  template_number: "SegmentTemplate",
  template_timeline: "SegmentTemplate + SegmentTimeline",
  list: "SegmentList",
  base: "SegmentBase",
};

const joined = (parts: readonly (string | null | undefined)[]): string =>
  parts.filter((p): p is string => p != null && p !== "").join(" · ");

/** Racine d'un MPD. */
export function isDash(root: StructureNode | null): boolean {
  return root?.kind.type === "manifest" && root.kind.format === "dash";
}

/** `MPD@type`. */
export const mpdType = (live: boolean): string => (live ? "dynamic" : "static");

/** Durée ISO 8601 telle que l'écrit un MPD : « PT5M48S », « PT1H0.5S » (millisecondes au plus). */
export function isoDuration(seconds: number): string {
  const ms = Math.max(0, Math.round(seconds * 1000));
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor(ms / 60_000) % 60;
  const s = (ms % 60_000) / 1000;
  const text = `${h > 0 ? `${h}H` : ""}${m > 0 ? `${m}M` : ""}${s > 0 ? `${s}S` : ""}`;
  return `PT${text === "" ? "0S" : text}`;
}

/** « Period[0] · p0 ». */
export function periodLabel(p: { period: number; id: string | null }): string {
  return joined([`Period[${p.period}]`, p.id]);
}

/** « start PT0S · durée PT5M48S » (sans durée : Period ouverte d'un direct). */
export function periodInfo(p: { start_s: number; duration_s: number | null }, t: T): string {
  const start = `start ${isoDuration(p.start_s)}`;
  return p.duration_s === null ? start : `${start} · ${t("tree-dash-duration", { duration: isoDuration(p.duration_s) })}`;
}

/** « AdaptationSet[0] · vidéo ». */
export function setLabel(s: Pick<SetSummary, "aset" | "content">, t: T): string {
  const content = t(`tree-dash-content-${s.content}`);
  return `AdaptationSet[${s.aset}] · ${content}`;
}

/** « mp4a.40.2 · fra · SegmentTemplate ». */
export function setInfo(s: Pick<SetSummary, "codecs" | "lang" | "addressing">): string {
  return joined([s.codecs, s.lang, s.addressing === null ? null : ADDRESSING[s.addressing]]);
}

/** « v1080 · 6 Mb/s ». */
export function repLabel(r: { rep_id: string; bandwidth?: number | null }, l: Lang): string {
  return joined([r.rep_id, r.bandwidth == null ? null : bandwidthLabel(r.bandwidth, l)]);
}

/**
 * Segments d'une Representation et leur origine ; « segments à lire » tant que son index ne l'est
 * pas ; `null` si le moteur ne sait pas les compter. Direct : ceux de la fenêtre, dit comme tel.
 */
export function repSegments(r: DashRepInfo, live: boolean, t: T, l: Lang): string | null {
  if (r.index_pending) return t("tree-dash-segments-pending");
  if (r.segments == null) return null;
  const args = { n: r.segments, count: formatInt(r.segments, l) };
  if (r.origin === "reconstructed") return t("tree-segments-reconstructed", args);
  if (r.origin === "listed") return t(live ? "tree-dash-segments-listed-window" : "tree-dash-segments-listed", args);
  return t(live ? "tree-dash-segments-computed-window" : "tree-dash-segments-computed", args);
}

/** « EventStream · SCTE-35 », sinon « EventStream[0] ». */
export function eventStreamLabel(stream: number, scheme: string | null): string {
  return scheme?.toLowerCase().startsWith("urn:scte:scte35:") === true ? "EventStream · SCTE-35" : `EventStream[${stream}]`;
}

/** Ligne d'information d'un nœud d'un MPD (`null` : pas un tel nœud, ou rien à dire). */
export function dashInfo(node: StructureNode, live: boolean, t: T, l: Lang): string | null {
  const k = node.kind;
  switch (k.type) {
    case "period":
      return periodInfo(k, t);
    case "adaptation_set":
      return setInfo(k);
    case "dash_representation":
      return k.codecs;
    case "event_stream":
      return joined([k.scheme, t("tree-dash-events", { n: k.events, count: formatInt(k.events, l) })]);
    case "variant": {
      if (k.dash == null) return null;
      const recon = k.reconstructed ?? 0;
      return joined([
        k.resolution === null ? null : `${k.resolution[0]}${NBSP}×${NBSP}${k.resolution[1]}`,
        repSegments(k.dash, live, t, l),
        recon > 0 ? t("tree-segments-reconstructed", { n: recon, count: formatInt(recon, l) }) : null,
      ]);
    }
    case "rendition":
      return k.dash == null ? null : repSegments(k.dash, live, t, l);
    default:
      return null;
  }
}

/** Identifiant de la colonne de droite : `@id` d'une Period ou d'une Representation, rang d'un AdaptationSet. */
export function dashId(node: StructureNode): string | null {
  const k = node.kind;
  switch (k.type) {
    case "period":
      return k.id;
    case "adaptation_set":
      return String(k.aset);
    case "dash_representation":
      return k.rep_id;
    case "variant":
    case "rendition":
      return k.dash?.rep_id ?? null;
    default:
      return null;
  }
}

/** Protection dite par le moteur pour un nœud d'un MPD (DASH.ENC.01). */
export function isProtected(node: StructureNode): boolean {
  const k = node.kind;
  switch (k.type) {
    case "adaptation_set":
      return k.protected;
    case "rendition":
      return k.dash?.protected === true;
    default:
      return false;
  }
}

/** Compte des Period, AdaptationSet et Representation d'un MPD (pied du panneau). */
export function dashCounts(root: StructureNode): { periods: number; sets: number; reps: number } {
  const out = { periods: 0, sets: 0, reps: 0 };
  for (const p of root.children) {
    if (p.kind.type !== "period") continue;
    out.periods += 1;
    for (const s of p.children) {
      if (s.kind.type !== "adaptation_set") continue;
      out.sets += 1;
      out.reps += s.children.length;
    }
  }
  return out;
}

/** « 2 Period · 4 AdaptationSet · 7 Representation ». */
export function dashCountsLabel(c: { periods: number; sets: number }, reps: string, t: T, l: Lang): string {
  return joined([
    t("tree-dash-periods", { n: c.periods, count: formatInt(c.periods, l) }),
    t("tree-dash-sets", { n: c.sets, count: formatInt(c.sets, l) }),
    reps,
  ]);
}

/**
 * Period repliées par défaut : toutes après la première, sauf celles qui portent `keep`
 * (Representation analysée ou demandée).
 */
export function foldedPeriods(root: StructureNode, keep: (node: StructureNode) => boolean): string[] {
  const holds = (node: StructureNode): boolean => keep(node) || node.children.some(holds);
  return root.children.filter((c) => c.kind.type === "period" && c.kind.period > 0 && !holds(c)).map((c) => c.id);
}
