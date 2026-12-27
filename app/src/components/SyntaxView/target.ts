// Champ demandé par la fiche (« Champ », UI.SHEET.02) dans les arbres d'une image : dans un jeu en vigueur
// (VPS, SPS, PPS, séquence MPEG-2), ou dans une unité de l'image (SEI, extension d'image).
import type { ActiveParamView, FieldTarget } from "@contract";
import type { NodeRef, UnitEntry } from "./rows";

/** Genre du jeu en vigueur qui porte une unité ; `null` : unité propre à son image. */
const SET_OF: Record<FieldTarget["kind"], ActiveParamView["kind"] | null> = {
  vps: "vps",
  sps: "sps",
  pps: "pps",
  sequence_header: "seq_header",
  sequence_extension: "seq_header",
  sequence_display_extension: "seq_header",
  picture_extension: null,
  sei: null,
};

/** Premier champ `target.field` lu dans `units` ; `inPicture` : `units` est celle dont il vient. */
export function findField(units: { params: readonly UnitEntry[]; au: readonly UnitEntry[] }, target: Pick<FieldTarget, "kind" | "id" | "field">, inPicture: boolean): NodeRef | null {
  const kind = SET_OF[target.kind];
  const among = kind === null ? (inPicture ? units.au : []) : units.params.filter((u) => u.set?.kind === kind && (kind === "seq_header" || u.set.id === target.id));
  for (const unit of among) {
    const node = unit.tree.nodes.findIndex((n) => n.name === target.field && n.value !== null && n.value.type !== "opaque");
    if (node >= 0) return { unit, node };
  }
  return null;
}
