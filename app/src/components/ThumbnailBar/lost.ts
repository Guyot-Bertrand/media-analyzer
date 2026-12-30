// Image perdue ou dégradée : libellé, détail et marque, communs à la vignette, à la vue Vidéo et au
// panneau Données (LOST.UI.01, LOST.UI.02).
import type { FrameItem, LostPicture, LostWhyName, PictureKind } from "@contract";
import type { useT } from "../../i18n/I18nProvider";

export type Translate = ReturnType<typeof useT>;

/** Image de l'index dont le début est perdu. */
export type LostItem = FrameItem & { lost: LostPicture };

export function isLost(i: FrameItem): i is LostItem {
  return i.lost !== undefined;
}

/** Lettre du badge de type : « ? » pour un type que rien n'a dit. */
export function typeLetter(p: PictureKind): string {
  return p === "UNKNOWN" ? "?" : p;
}

/** Libellé court de la case. Un nombre d'images approché ou inconnu passe avant la raison. */
export function lostLabel(t: Translate, lost: LostPicture): string {
  if (lost.count.type === "about") return t("lost-label-about", { n: lost.count.pictures });
  if (lost.count.type === "unknown") return t("lost-label-unknown");
  switch (lost.why) {
    case "slice_start":
    case "pes_start":
      return t("lost-label-start");
    case "before_pmt":
      // Rien ne dit que ce début est perdu : il est avant la PMT.
      return t("lost-label-not-read");
    case "capture_start":
      return t("lost-label-capture");
    case "nothing":
      return t("lost-label-nothing");
  }
}

/** Raison d'une image seule. */
const WHY = {
  slice_start: "lost-why-slice-start",
  pes_start: "lost-why-pes-start",
  nothing: "lost-why-nothing",
  capture_start: "lost-why-capture-start",
  before_pmt: "lost-why-before-pmt",
} as const satisfies Record<LostWhyName, string>;

/** Raison, en une phrase. */
function reason(t: Translate, { why, count }: LostPicture): string {
  if (count.type === "about") return t("lost-why-about", { n: count.pictures });
  if (count.type === "unknown") return t("lost-why-unknown", { why: count.why });
  return t(WHY[why]);
}

/** PTS d'une image : lu, estimé, inconnu, ou absent du flux. `pts_unknown` se lit d'abord. */
function ptsText(t: Translate, i: FrameItem): string {
  if (i.pts_unknown === true) return t("lost-pts-unknown");
  if (i.pts === null) return t("thumb-tip-no-pts");
  return t(i.pts_estimated ? "lost-pts-estimated" : "thumb-tip-pts", { pts: i.pts });
}

/**
 * Ce qu'on sait de l'image, une ligne par fait : raison, octets reçus, position et paquet, paquets
 * perdus, PTS, et numéros approximatifs s'il y a lieu. Une image commencée avant le fichier, ou avant
 * la PMT, n'a pas forcément perdu de paquets : leur nombre n'est alors dit que s'il est établi.
 */
export function lostDetail(t: Translate, item: LostItem): string[] {
  const { lost } = item;
  const place = [t("thumb-tip-offset", { offset: item.offset })];
  if (item.packet !== null) place.push(t("thumb-tip-packet", { packet: item.packet }));
  const lines = [reason(t, lost), t("lost-bytes", { n: item.size }), place.join(t("thumb-tip-sep"))];
  if (lost.packets_min !== undefined) lines.push(t("lost-packets", { n: lost.packets_min }));
  else if (lost.why !== "capture_start" && lost.why !== "before_pmt") lines.push(t("lost-packets-unknown"));
  lines.push(ptsText(t, item));
  if (lost.count.type !== "one") lines.push(t("lost-numbers-approximate"));
  return lines;
}

/** L'image a perdu des octets, ou peut dépendre d'une image perdue ou abîmée, ou d'un segment absent. */
export function isDegraded(i: FrameItem): boolean {
  return !isLost(i) && (i.damaged || i.degraded_by !== undefined || i.absent_segment === true);
}

/** Pourquoi l'image est dégradée (ses propres octets d'abord) ; `null` si elle ne l'est pas. */
export function degradedDetail(t: Translate, i: FrameItem): string | null {
  if (isLost(i)) return null;
  if (i.damaged) return t("thumb-tip-damaged");
  if (i.absent_segment === true) return t("lost-depends-segment");
  const by = i.degraded_by;
  // `lost` vaut aussi pour un début d'avant le fichier ou la PMT : il manque, il n'est pas dit perdu.
  return by === undefined ? null : t("lost-depends", { n: by.pres_idx, state: by.lost ? "lost" : "damaged" });
}
