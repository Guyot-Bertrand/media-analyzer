// Textes et infobulles des lignes de la vue Syntaxe : nom de l'unité ou de l'élément (normatif,
// jamais traduit), valeur en décimal ou en hexadécimal, longueur et offset en bits,
// interprétation rendue par le moteur, gravité de la faute. Rien n'est déduit ici : le codec vient
// du contrat (`VideoInfo.codec`), la gravité des nœuds (`SyntaxNodeView.severity`).
import type { ActiveParamView, CodecName, InterpView, NodeValue, ParamSetName, Severity, SyntaxNodeView } from "@contract";
import { formatHex } from "../../format/pid";
import type { useMsg, useT } from "../../i18n/I18nProvider";
import type { LedState } from "../Led/Led";
import type { SyntaxRow, UnitEntry } from "./rows";
import type { RowView } from "./SyntaxPane";

/** Nom d'un jeu de paramètres (normatif, jamais traduit). */
const SET_NAMES: Record<ParamSetName, string> = {
  vps: "VPS",
  sps: "SPS",
  pps: "PPS",
  sei: "SEI",
  aud: "AUD",
  seq_header: "sequence_header",
  seq_ext: "sequence_extension",
  gop_header: "group_of_pictures_header",
};

/** Jeux MPEG-2 : pas d'identifiant. */
const NO_ID: ReadonlySet<ParamSetName> = new Set(["seq_header", "seq_ext", "gop_header"]);

/** Nom d'un jeu en vigueur : « SPS 0 », « sequence_header ». */
export function setLabel(set: ActiveParamView): string {
  return NO_ID.has(set.kind) ? SET_NAMES[set.kind] : `${SET_NAMES[set.kind]} ${set.id}`;
}

/** Nom d'un élément avec ses indices : « offset_for_ref_frame[2] ». */
function nodeName(n: SyntaxNodeView): string {
  return n.name + n.idx.map((i) => `[${i}]`).join("");
}

/**
 * Nom d'une unité de l'access unit selon le codec de la piste (contrat) : H.264 et HEVC, nom du
 * type de NAL rendu par le moteur (interprétation de `nal_unit_type`, telle quelle) et son numéro ;
 * MPEG-2, nom de la 1re structure et octet du code de début ; codec pas encore connu, nom de la
 * 1re structure et numéro brut.
 */
export function unitLabel(unit: UnitEntry, codec: CodecName | null, upper: boolean): string {
  const nodes = unit.tree.nodes;
  const first = nodes[0]?.name ?? "—";
  switch (codec) {
    case "h264":
    case "hevc": {
      const type = nodes.find((n) => n.name === "nal_unit_type");
      const name = type?.interp?.type === "name" ? type.interp.name : first;
      return `${name} (${unit.unitType ?? "—"})`;
    }
    case "mpeg2":
      return `${first} (${unit.unitType === null ? "—" : formatHex(unit.unitType, 2, upper)})`;
    case null:
      return `${first} (${unit.unitType ?? "—"})`;
  }
}

export const LED_OF: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };

const RANK: Record<Severity, number> = { error: 0, warning: 1, info: 2 };

/** Gravité la plus haute des nœuds d'un arbre (erreur, puis avertissement, puis information). */
export function worstSeverity(nodes: readonly SyntaxNodeView[]): Severity | null {
  let worst: Severity | null = null;
  for (const n of nodes) {
    if (n.severity !== null && (worst === null || RANK[n.severity] < RANK[worst])) worst = n.severity;
  }
  return worst;
}

/** Valeur affichée d'un champ, en décimal ou en hexadécimal. */
export function valueText(v: NodeValue | null, hex: boolean, upper: boolean): string {
  if (v === null) return "";
  const num = (x: number): string => {
    const neg = x < 0;
    const abs = Math.abs(x);
    return `${neg ? "−" : ""}${hex ? formatHex(abs, 1, upper) : String(abs)}`;
  };
  switch (v.type) {
    case "u":
    case "s":
      return num(v.value);
    case "flag":
      return num(v.value ? 1 : 0);
    case "opaque":
      return "—";
  }
}

export interface RowViewContext {
  t: ReturnType<typeof useT>;
  msg: ReturnType<typeof useMsg>;
  /** Entier formaté dans la langue de l'interface. */
  n: (v: number) => string;
  hex: boolean;
  upper: boolean;
  codec: CodecName | null;
  /** Pourquoi les unités d'un jeu ne sont pas situées (journal du moteur). */
  unknownText: (set: ActiveParamView) => string;
}

const EMPTY: RowView = { label: "", normative: true, value: "", len: "", off: "", interp: "", tip: "", led: null, severity: null, capped: false };

/** Constructeur des textes d'une ligne (en-tête d'unité ou élément). */
export function rowViewer(c: RowViewContext): (row: SyntaxRow) => RowView {
  const { t, msg, n } = c;
  const interpText = (v: InterpView | null): string => (v === null ? "" : v.type === "name" ? v.name : msg(v.message));
  const term = (name: string): string | null => {
    const id = `term-${name}`;
    const s = t(id);
    return s === id ? null : s;
  };
  return (row) => {
    const unit = row.unit;
    const tree = unit.tree;
    if (row.node === null) {
      const label =
        unit.set === null
          ? unitLabel(unit, c.codec, c.upper)
          : unit.treeIdx === 0
            ? setLabel(unit.set)
            : `${setLabel(unit.set)} · ${tree.nodes[0]?.name ?? ""}`;
      let bits = 0;
      for (let k = 0; k < tree.nodes.length; k = Math.max(k + 1, tree.nodes[k]?.children[1] ?? 0)) bits += tree.nodes[k]?.bit_len ?? 0;
      const bytesText = t("syntax-unit-bytes", { n: tree.stream_len, count: n(tree.stream_len) });
      const facts = [unit.auOffset === null ? t("syntax-unit-at-unknown") : t("syntax-unit-at", { offset: n(unit.auOffset) }), bytesText];
      if (tree.emulation.length > 0) facts.push(t("syntax-unit-emulation", { n: tree.emulation.length, count: n(tree.emulation.length) }));
      if (tree.end !== "complete") facts.push(t(`syntax-end-${tree.end}`));
      if (tree.capped) facts.push(t("syntax-capped"));
      const tips: string[] = [];
      if (unit.set !== null) {
        tips.push(t("syntax-set-tip", { frame: n(unit.set.decode_idx), offset: n(unit.set.offset) }));
        if (!unit.set.offset_known) tips.push(c.unknownText(unit.set));
        else if (unit.auOffset === null) tips.push(t("syntax-set-not-in-au"));
      } else {
        tips.push(t("syntax-unit-tip", { offset: n(unit.auOffset ?? 0) }));
      }
      tips.push(t("syntax-row-hint"));
      // LED de l'en-tête : gravité la plus haute de l'unité, information comprise ; la ligne
      // elle-même ne prend pas de couleur (la maquette ne colore que les éléments).
      const severity = worstSeverity(tree.nodes);
      return {
        label,
        normative: true,
        value: "",
        len: n(bits),
        off: "",
        interp: facts.join(" · "),
        tip: tips.join("\n"),
        led: severity === null ? null : LED_OF[severity],
        severity: null,
        capped: false,
      };
    }
    const node = tree.nodes[row.node];
    if (node === undefined) return EMPTY;
    const capped = node.name === "not_detailed_data";
    const tips: string[] = [];
    const termTip = term(node.name);
    if (capped) tips.push(t("syntax-capped-tip"));
    else if (termTip !== null) tips.push(termTip);
    else tips.push(node.value === null ? t("syntax-group-tip") : t("syntax-field-tip"));
    if (node.fault !== null) tips.push(msg(node.fault));
    for (const f of node.more_faults) tips.push(msg(f));
    tips.push(t("syntax-row-hint"));
    return {
      label: nodeName(node),
      normative: true,
      value: valueText(node.value, c.hex, c.upper),
      len: n(node.bit_len),
      off: n(node.bit_offset),
      interp: interpText(node.interp),
      tip: tips.join("\n"),
      led: node.severity === null ? null : LED_OF[node.severity],
      severity: node.severity,
      capped,
    };
  };
}
