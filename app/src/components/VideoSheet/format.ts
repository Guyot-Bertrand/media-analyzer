// Valeurs de la fiche en clair (`SheetValue`), dans la langue de l'interface : le moteur ne donne que
// des nombres, des codes et des noms normatifs. Une valeur absente n'est jamais supposée.
import type { ChromaName, CodecName, FactName, HdrNatureName, HrdRateView, InterpView, MsgRef, PictureCodingName, RatioView, RawField, SheetRow, SheetValue } from "@contract";
import { formatDecimal, formatInt, formatTrimmed } from "../../i18n/format";
import type { UiLocale } from "../../i18n/locale";
import type { Translate } from "./why";

export interface SheetFormat {
  t: Translate;
  msg: (m: MsgRef) => string;
  l: UiLocale;
  codec: CodecName;
  /** Contrôle fait, à venir ou à demander : une mesure pas encore faite est « en attente », pas absente. */
  measuring: boolean;
  /** Vidéo HEVC codée en trames : tailles et rapport d'image sont ceux d'une trame. */
  oneField: boolean;
}

const NBSP = "\u00a0";
const SEP = " · ";

/** Débit : « 23,8 Mb/s » (fr), « 23.8 Mb/s » (en), « 730,82 kb/s ». */
export function rateText(bitsPerSecond: number, l: UiLocale): string {
  // Seuil sur la valeur arrondie : jamais « 1 000 kb/s ».
  if (bitsPerSecond >= 999_995) return `${formatTrimmed(bitsPerSecond / 1e6, l)}${NBSP}Mb/s`;
  if (bitsPerSecond >= 1000) return `${formatTrimmed(bitsPerSecond / 1000, l)}${NBSP}kb/s`;
  return `${formatInt(bitsPerSecond, l)}${NBSP}b/s`;
}

/** Tampon en bits : « 30 Mbit », « 800 kbit ». */
function bitsText(bits: number, l: UiLocale): string {
  return bits >= 999_995 ? `${formatTrimmed(bits / 1e6, l)}${NBSP}Mbit` : `${formatTrimmed(bits / 1000, l)}${NBSP}kbit`;
}

const ratio = (r: RatioView): string => `${r.num}:${r.den}`;
const perSecond = (r: RatioView, l: UiLocale): string => formatTrimmed(r.den === 0 ? 0 : r.num / r.den, l);
const seconds = (ticks: number, l: UiLocale): string => `${formatTrimmed(ticks / 90_000, l)}${NBSP}s`;

function interp(v: InterpView, f: SheetFormat): string {
  return v.type === "name" ? v.name : f.msg(v.message);
}

const CHROMA = {
  monochrome: "4:0:0",
  c420: "4:2:0",
  c422: "4:2:2",
  c444: "4:4:4",
} as const satisfies Record<ChromaName, string>;

const CODING = {
  frames: "sheet-coding-frames",
  frames_or_fields: "sheet-coding-frames-or-fields",
  mbaff: "sheet-coding-mbaff",
  fields: "sheet-coding-fields",
} as const satisfies Record<PictureCodingName, string>;

/** `pic_struct` de H.264 (0 à 8) et de HEVC (0 à 12) : textes de la colonne d'interprétation. */
const PIC_STRUCT = [
  "syn-pic-struct-frame",
  "syn-pic-struct-top",
  "syn-pic-struct-bottom",
  "syn-pic-struct-top-bottom",
  "syn-pic-struct-bottom-top",
  "syn-pic-struct-top-bottom-top",
  "syn-pic-struct-bottom-top-bottom",
  "syn-pic-struct-doubling",
  "syn-pic-struct-tripling",
  "syn-pic-struct-top-prev-bottom",
  "syn-pic-struct-bottom-prev-top",
  "syn-pic-struct-top-next-bottom",
  "syn-pic-struct-bottom-next-top",
] as const;
/** `picture_structure` de MPEG-2 (0 : réservé). */
const PICTURE_STRUCTURE = [null, "syn-pic-struct-top", "syn-pic-struct-bottom", "sheet-pic-frame"] as const;

const CHROMA_LOC = [
  "syn-chroma-loc-left",
  "syn-chroma-loc-center",
  "syn-chroma-loc-top-left",
  "syn-chroma-loc-top",
  "syn-chroma-loc-bottom-left",
  "syn-chroma-loc-bottom",
] as const;

const HDR = {
  sdr: "SDR",
  pq: null,
  hdr10: "HDR10",
  hdr10_plus: "HDR10+",
  hlg: "HLG",
  dolby_vision: "Dolby Vision",
} as const satisfies Record<HdrNatureName, string | null>;

/** Primaires connues, `[vert, bleu, rouge, blanc]`, par pas de 0,00002 (blanc D65). */
const PRIMARIES: readonly [string, readonly (readonly [number, number])[]][] = [
  ["P3-D65", [[13250, 34500], [7500, 3000], [34000, 16000], [15635, 16450]]],
  ["BT.2020", [[8500, 39850], [6550, 2300], [35400, 14600], [15635, 16450]]],
  ["BT.709", [[15000, 30000], [7500, 3000], [32000, 16500], [15635, 16450]]],
];

/** Nom des primaires, à 0,0002 près (arrondis des encodeurs) ; `null` : aucune connue. */
function primariesName(p: readonly (readonly [number, number])[]): string | null {
  const near = (a: readonly [number, number], b: readonly [number, number] | undefined): boolean =>
    b !== undefined && Math.abs(a[0] - b[0]) <= 10 && Math.abs(a[1] - b[1]) <= 10;
  return PRIMARIES.find(([, known]) => p.length === known.length && p.every((c, i) => near(c, known[i])))?.[0] ?? null;
}

/** Débits d'un HRD : son entrée la plus haute, et le nombre des autres. */
function hrd(name: string, rates: readonly HrdRateView[], f: SheetFormat): string | null {
  const top = rates.reduce<HrdRateView | null>((a, b) => (a === null || b.bit_rate > a.bit_rate ? b : a), null);
  if (top === null) return null;
  const text = `${name} ${rateText(top.bit_rate, f.l)} (${top.cbr ? "CBR" : "VBR"}, CPB ${bitsText(top.cpb_size, f.l)})`;
  return rates.length === 1 ? text : `${text} ${f.t("sheet-v-hrd-more", { n: rates.length - 1 })}`;
}

/** Faits que seule la lecture du flux donne. */
const MEASURED: ReadonlySet<FactName> = new Set(["rap_interval", "bitrate"]);

function absentText(row: SheetRow, f: SheetFormat): string {
  if (MEASURED.has(row.fact)) return f.t(f.measuring ? "sheet-v-measure-pending" : "sheet-v-not-measured");
  return f.t(row.verdict === "not_applicable" ? "sheet-v-unknown" : "sheet-v-absent");
}

/** Valeur d'une ligne, en clair. */
export function valueText(row: SheetRow, f: SheetFormat): string {
  const { t, l } = f;
  const v: SheetValue = row.value;
  const parts: (string | null)[] = [];
  switch (v.type) {
    case "absent":
      return absentText(row, f);
    case "size":
      parts.push(t(v.one_field ? "sheet-v-size-field" : "sheet-v-size", { size: `${v.width} × ${v.height}` }));
      if (v.coded_width !== v.width || v.coded_height !== v.height) {
        parts.push(t("sheet-v-size-coded", { size: `${v.coded_width} × ${v.coded_height}` }));
      }
      break;
    case "scan":
      if (v.scan === "unknown") return t("sheet-v-scan-unknown");
      parts.push(t(v.scan === "progressive" ? "sheet-v-progressive" : "sheet-v-interlaced"));
      if (v.scan === "interlaced" || v.coding !== "frames") parts.push(t(CODING[v.coding]));
      break;
    case "aspect": {
      if (v.sar === null && v.dar === null) return t("sheet-v-unspecified");
      if (v.sar !== null) parts.push(`SAR ${ratio(v.sar)}`);
      if (v.dar !== null) parts.push(f.oneField ? t("sheet-v-one-field", { value: ratio(v.dar) }) : ratio(v.dar));
      break;
    }
    case "crop": {
      if (v.display_width !== null && v.display_height !== null) {
        return t("sheet-v-display-area", { size: `${v.display_width} × ${v.display_height}` });
      }
      if (v.left > 0) parts.push(t("sheet-v-crop-left", { px: formatInt(v.left, l) }));
      if (v.right > 0) parts.push(t("sheet-v-crop-right", { px: formatInt(v.right, l) }));
      if (v.top > 0) parts.push(t("sheet-v-crop-top", { px: formatInt(v.top, l) }));
      if (v.bottom > 0) parts.push(t("sheet-v-crop-bottom", { px: formatInt(v.bottom, l) }));
      if (parts.length === 0) return t("sheet-v-none");
      break;
    }
    case "frame_rate": {
      const rate = t("sheet-v-fps", { rate: perSecond(v.rate, l) });
      parts.push(v.picture_rate === null ? rate : `${rate} ${t("sheet-v-fields-rate", { rate: perSecond(v.picture_rate, l) })}`);
      if (v.fixed === true) parts.push(t("sheet-v-fixed-rate"));
      break;
    }
    case "pic_struct": {
      const id = (f.codec === "mpeg2" ? PICTURE_STRUCTURE : PIC_STRUCT)[v.value] ?? null;
      return id === null ? t("sheet-v-reserved", { code: v.value }) : t(id);
    }
    case "output_order":
      if (v.max_reorder !== null) {
        parts.push(v.max_reorder === 0 ? t("sheet-v-no-reorder") : t("sheet-v-reorder", { n: v.max_reorder }));
        // H.265 §7.4.3.2.1 : SpsMaxLatencyPictures ; 0 : aucune limite dite.
        if (v.max_latency_plus1 !== null && v.max_latency_plus1 > 0) {
          parts.push(t("sheet-v-latency", { n: v.max_reorder + v.max_latency_plus1 - 1 }));
        }
      }
      // Type 2 (H.264 §8.2.1.3) : l'ordre de sortie est celui du décodage.
      if (v.poc_type === 2 && v.max_reorder !== 0) parts.push(t("sheet-v-no-reorder"));
      if (v.low_delay !== null) parts.push(t(v.low_delay ? "sheet-v-low-delay" : "sheet-v-b-pictures"));
      if (parts.length === 0) return t("sheet-v-unspecified");
      break;
    case "profile":
      return interp(v.name, f);
    case "level":
      if (v.tier !== null) parts.push(interp(v.tier, f));
      parts.push(v.name === null ? t("sheet-v-reserved", { code: v.idc }) : interp(v.name, f));
      break;
    case "chroma":
      return v.chroma === "monochrome" ? `${CHROMA.monochrome} (${t("sheet-v-monochrome")})` : CHROMA[v.chroma];
    case "bit_depth":
      return v.luma === v.chroma ? t("sheet-v-bits", { n: v.luma }) : t("sheet-v-bits-two", { luma: v.luma, chroma: v.chroma });
    case "entropy":
      parts.push(v.mode.toUpperCase());
      if (v.transform_8x8 === true) parts.push(t("sheet-v-transform-8x8"));
      break;
    case "references":
      if (v.max_ref_frames !== null) parts.push(t("sheet-v-refs", { n: v.max_ref_frames }));
      if (v.dpb !== null) parts.push(t("sheet-v-dpb", { n: v.dpb }));
      if (parts.length === 0) return t("sheet-v-unspecified");
      break;
    case "tiles":
      parts.push(v.columns === 1 && v.rows === 1 ? t("sheet-v-no-tiles") : `${v.columns} × ${v.rows}`);
      if (v.wavefront) parts.push("WPP");
      if (v.ctb_size !== null) parts.push(`CTB ${v.ctb_size} × ${v.ctb_size}`);
      break;
    case "colour":
      parts.push(v.name === null ? t("sheet-v-reserved", { code: v.code }) : interp(v.name, f));
      if (v.preferred !== null) parts.push(t("sheet-v-preferred", { transfer: v.preferred === 18 ? "HLG" : String(v.preferred) }));
      break;
    case "range":
      return t(v.full ? "sheet-v-range-full" : "sheet-v-range-limited");
    case "chroma_loc": {
      const one = (n: number): string => {
        const id = CHROMA_LOC[n];
        return id === undefined ? t("sheet-v-reserved", { code: n }) : t("sheet-v-chroma-loc", { n, place: t(id) });
      };
      parts.push(one(v.top));
      if (v.bottom !== v.top) parts.push(one(v.bottom));
      break;
    }
    case "hdr":
      parts.push(HDR[v.nature] ?? t("sheet-v-pq-bare"));
      if (v.dovi_profile !== null) parts.push(t("sheet-v-dovi-profile", { n: v.dovi_profile }));
      break;
    case "mastering": {
      const nits = (x: number | null, digits: number | null): string =>
        x === null ? "?" : digits === null ? formatTrimmed(x / 10_000, l) : formatDecimal(x / 10_000, digits, l);
      parts.push(primariesName(v.primaries) ?? t("sheet-v-other-primaries"));
      parts.push(`${nits(v.max_luminance, null)} / ${nits(v.min_luminance, 4)}${NBSP}cd/m²`);
      break;
    }
    case "content_light": {
      const nits = (x: number | null): string => (x === null ? t("sheet-v-unspecified") : formatInt(x, l));
      return `MaxCLL ${nits(v.max_cll)}${SEP}MaxFALL ${nits(v.max_fall)}${v.max_cll === null && v.max_fall === null ? "" : `${NBSP}cd/m²`}`;
    }
    case "dynamic_hdr":
      if (v.hdr10plus) parts.push("HDR10+");
      if (v.dovi !== null) parts.push(`Dolby Vision ${t("sheet-v-dovi", { profile: v.dovi.profile, level: v.dovi.level })}`);
      else if (v.dolby_vision) parts.push("Dolby Vision");
      if (parts.length === 0) return t("sheet-v-none");
      break;
    case "rap_interval":
      parts.push(t("sheet-v-max", { value: seconds(v.max, l) }));
      parts.push(v.mean === null ? t("sheet-v-one-access") : t("sheet-v-mean", { value: seconds(v.mean, l) }));
      break;
    case "random_access":
      return t(v.flag ? "sheet-v-indicator-on" : "sheet-v-indicator-off");
    case "delimiters":
      return t(v.present ? "sheet-v-present" : "sheet-v-missing");
    case "bitrate":
      parts.push(hrd(v.vcl.length > 0 ? "HRD NAL" : "HRD", v.nal, f), hrd("HRD VCL", v.vcl, f));
      if (v.vbv !== null) {
        parts.push(t("sheet-v-declared-rate", { rate: rateText(v.vbv.bit_rate, l) }));
        parts.push(`VBV ${formatTrimmed(v.vbv.buffer / 8 / 1024, l)}${NBSP}${l === "fr" ? "Kio" : "KiB"}`);
      }
      if (v.measured_max !== null) parts.push(t("sheet-v-measured-max", { rate: rateText(v.measured_max, l) }));
      else parts.push(t(f.measuring ? "sheet-v-measured-pending" : "sheet-v-measured-none"));
      break;
  }
  return parts.filter((p) => p !== null).join(SEP);
}

/** Valeur faite des seuls noms normatifs et nombres du flux, sans texte du catalogue : à ne pas traduire. */
export function isNameOnly(row: SheetRow, f: SheetFormat): boolean {
  let written = false;
  valueText(row, {
    ...f,
    t: (...a) => {
      written = true;
      return f.t(...a);
    },
    msg: (...a) => {
      written = true;
      return f.msg(...a);
    },
  });
  return !written;
}

/** Champ codé : « level_idc = 40 », « bit_rate_value_minus1[0] = 78124 ». */
function rawField(r: RawField): string {
  const name = r.name + r.idx.map((i) => `[${i}]`).join("");
  if (r.value.type === "opaque") return name;
  return `${name} = ${r.value.type === "flag" ? (r.value.value ? 1 : 0) : r.value.value}`;
}

/** Valeur brute d'une ligne : ses champs codés, ou d'où vient une valeur qui n'en a pas ; vide si absente. */
export function rawText(row: SheetRow, f: SheetFormat): string {
  if (row.raw.length > 0) return row.raw.map(rawField).join(SEP);
  if (row.value.type === "absent") return "";
  if (row.container === true) return f.t("sheet-raw-container");
  if (MEASURED.has(row.fact)) return f.t(row.value.type === "bitrate" && row.value.measured_max === null ? "sheet-v-not-measured" : "sheet-raw-measured");
  // MPEG-2 : 8 bits, sans champ qui le dise.
  return f.t(row.fact === "bit_depth" ? "sheet-raw-implied" : "sheet-raw-seen");
}
