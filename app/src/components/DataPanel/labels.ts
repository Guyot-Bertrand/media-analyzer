// Libellés du panneau Données (DataPanel.dc.html) qui ne dépendent pas de la langue, ou ne
// dépendent que de la traduction donnée : rapports d'aspect, état d'alignement d'une piste, durée
// et écart de PTS (horloge de 90 kHz, PTS sur 33 bits).
import type { AlignStatusName, CodecName, AudioCodecName, ParamSetName, RatioView } from "@contract";
import { formatPid } from "../../format/pid";

/** « SAR 1:1 », « DAR 16:9 » ; « SAR — » sans valeur. */
export function aspectLabel(kind: "sar" | "dar", r: RatioView | null): string {
  const name = kind.toUpperCase();
  return r === null ? `${name} —` : `${name} ${r.num}:${r.den}`;
}

/** État de l'alignement d'une piste (`near_discontinuity` ⇒ « jusqu'à N unités non alignées »). */
export function alignLabel(
  s: AlignStatusName,
  t: (id: string, args?: Record<string, number>) => string,
): string {
  switch (s.type) {
    case "complete":
      return t("data-align-complete");
    case "partial":
      return t("data-align-partial");
    case "near_discontinuity":
      return t("data-align-near", { n: s.unaligned });
  }
}

const TICKS = 90_000;
const PTS_MODULO = 2 ** 33;

/** Durée en ticks de 90 kHz : « 00:23:01.840 » (heures, minutes, secondes, millisecondes). */
export function durationLabel(ticks: number): string {
  const ms = Math.floor((ticks * 1000) / TICKS);
  const two = (v: number): string => String(v).padStart(2, "0");
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor(ms / 60_000) % 60;
  const s = Math.floor(ms / 1000) % 60;
  return `${two(h)}:${two(m)}:${two(s)}.${String(ms % 1000).padStart(3, "0")}`;
}

/**
 * `pts − pts0` sur 33 bits (un PTS qui a franchi 2^33 reste après le premier) ; `null` au-delà de
 * 2^32 (moitié du cycle) : le PTS a reculé ou sauté (discontinuité), l'écart n'a pas de sens.
 */
export function ptsDelta(pts: number, pts0: number): number | null {
  const d = (((pts - pts0) % PTS_MODULO) + PTS_MODULO) % PTS_MODULO;
  return d > PTS_MODULO / 2 ? null : d;
}

/** PID en hexadécimal sur quatre chiffres, puis en décimal : « 0x0100 (256) ». */
export function pidLabel(pid: number): string {
  return `${formatPid(pid, true)} (${pid})`;
}

/** PID en hexadécimal sur quatre chiffres : « 0x0101 ». */
export function pidHex(pid: number): string {
  return formatPid(pid, true);
}

/** Noms normatifs des codecs vidéo (jamais traduits). */
export const CODEC_NAMES: Record<CodecName, string> = {
  hevc: "HEVC / H.265",
  h264: "AVC / H.264",
  mpeg2: "MPEG-2 Video",
};

/** Noms courts des codecs vidéo (en-tête de la vue, barre d'état ; jamais traduits). */
export const CODEC_SHORT_NAMES: Record<CodecName, string> = {
  hevc: "HEVC",
  h264: "H.264",
  mpeg2: "MPEG-2",
};

/** Noms normatifs des codecs audio (jamais traduits). */
export const AUDIO_CODEC_NAMES: Record<AudioCodecName, string> = {
  aac_adts: "AAC (ADTS)",
  aac: "AAC",
  aac_latm: "AAC (LATM)",
  ac3: "AC-3",
  eac3: "E-AC-3",
  ac4: "AC-4",
  mpeg_audio: "MPEG audio",
};

/** Noms normatifs des unités de paramètres (toutes, AUD comprise). */
const PARAM_NAMES: Record<ParamSetName, string> = {
  vps: "VPS",
  sps: "SPS",
  pps: "PPS",
  sei: "SEI",
  aud: "AUD",
  seq_header: "sequence_header",
  seq_ext: "sequence_extension",
  gop_header: "group_of_pictures_header",
};

/** Jeux de paramètres présents : « VPS · SPS · PPS · SEI » (AUD omis, comme les vignettes). */
export function paramsLabel(sets: readonly ParamSetName[]): string {
  const names = sets.filter((s) => s !== "aud").map((s) => PARAM_NAMES[s]);
  return names.length === 0 ? "—" : names.join(" · ");
}
