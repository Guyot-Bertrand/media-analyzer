// Vue hexadécimale synchronisée (SyntaxView.dc.html, SYN.VIEW.03) : octets de l'unité de l'élément
// sélectionné, lus par `syntax_bytes` dans l'AU qui les porte (adresses en octets depuis le début de
// cette AU), octets d'émulation compris et marqués. Les octets qui portent l'élément sont surlignés
// et ses bits marqués sous l'en-tête ; un clic sur un octet (ou Entrée sur l'octet actif) choisit le
// premier élément qui y commence. Lignes de 16 octets virtualisées (`windowFor`) ; un seul arrêt de
// tabulation, octet actif décrit au clavier. Réutilisée pour le mode Octets du détail d'une boîte
// (M8b, BoxTree.dc.html) : page de 4 Kio, adresses depuis `base`, en-tête surligné (`marked`), sans
// bits ni second afficheur.
import { useViewport } from "../../hooks/useViewport";
import type { SyntaxNodeView } from "@contract";
import { useCallback, useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { formatHex } from "../../format/pid";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { bitsInByte, streamBytesOf, unwrappedByteOf } from "../../syntax/bits";
import { scrollTopFor, windowFor } from "../ReportTable/pages";
import { Tooltip } from "../Tooltip/Tooltip";
import "./HexView.css";

/** Octets par ligne. */
const PER_ROW = 16;
/** Hauteur d'une ligne (px), celle de la maquette. */
const ROW_H = 18;
/** Octets au plus dont les bits sont détaillés sous l'en-tête. */
export const MAX_BIT_BYTES = 8;

/** Unité montrée : ses octets dans l'AU et ses octets d'émulation. */
export interface HexUnit {
  /** Clé de l'unité (une autre unité repart du début). */
  key: string;
  /** 1er octet de l'unité dans l'AU. */
  auOffset: number;
  /** Octets de l'unité dans le flux, octets d'émulation compris. */
  length: number;
  emulation: readonly number[];
}

export function HexView({
  unit,
  bytes,
  node,
  upper,
  status,
  onPick,
  base = 0,
  marked: markedRange,
  summary: summaryText,
  title,
  legend,
  bits: showBits = true,
}: {
  unit: HexUnit | null;
  /** Octets de l'AU (`syntax_bytes`), `null` tant qu'ils ne sont pas là. */
  bytes: Uint8Array | null;
  /** Élément sélectionné (dans `unit`). */
  node: SyntaxNodeView | null;
  upper: boolean;
  /** État à montrer à la place des octets (chargement, échec, octets indisponibles). */
  status: ReactNode;
  /** Octet cliqué, en octets depuis le début de l'unité dans le flux. */
  onPick: (byte: number) => void;
  /** Ajouté aux adresses montrées (octets d'une boîte : son offset dans la portée). */
  base?: number;
  /** Octets surlignés sans élément de syntaxe (en-tête d'une boîte), depuis le début de l'unité. */
  marked?: { first: number; last: number } | null;
  /** En-tête de la vue, titre et légende, à la place de ceux de la vue Syntaxe. */
  summary?: string;
  title?: string;
  legend?: string;
  /** Bits de l'élément sous l'en-tête (vue Syntaxe). */
  bits?: boolean;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const baseId = useId();
  const hex = (v: number, digits: number): string => formatHex(v, digits, upper);

  const range =
    markedRange !== undefined ? markedRange : unit !== null && node !== null ? streamBytesOf(node.bit_offset, node.bit_len, unit.emulation) : null;
  const marked = (rel: number): boolean =>
    range !== null && (node !== null || markedRange !== undefined) && unit !== null && rel >= range.first && rel <= range.last && unwrappedByteOf(rel, unit.emulation) !== null;

  // Octet actif (clavier), propre à l'unité ; suit la sélection.
  const [activeState, setActiveState] = useState<{ owner: string; byte: number } | null>(null);
  const unitKey = unit?.key ?? "";
  // Octets reçus plus courts que l'unité : ceux qui existent sont montrés, le manque est dit.
  const held = unit === null || bytes === null ? null : Math.max(0, bytes.length - unit.auOffset);
  const length = unit === null ? 0 : Math.min(unit.length, held ?? unit.length);
  const missing = unit !== null && held !== null && held < unit.length ? unit.length - held : 0;
  const active = activeState !== null && activeState.owner === unitKey && activeState.byte < length ? activeState.byte : (range?.first ?? 0);
  const rowsCount = Math.ceil(length / PER_ROW);

  const [scroll, setScroll] = useState<{ owner: string; top: number }>({ owner: "", top: 0 });
  const scrollTop = scroll.owner === unitKey ? scroll.top : 0;
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const attach = useCallback((el: HTMLDivElement | null) => {
    scrollerRef.current = el;
    setScroller(el);
  }, []);
  const viewport = useViewport(scroller);
  const win = windowFor(rowsCount, ROW_H, scrollTop, viewport);

  /** Ligne de l'octet `rel` gardée en vue. */
  const show = (rel: number): void => {
    const el = scrollerRef.current;
    if (el === null) return;
    const raw = scrollTopFor(Math.floor(rel / PER_ROW), rowsCount, ROW_H, el.scrollTop, viewport);
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    if (el.scrollTop !== st) el.scrollTop = st;
    setScroll({ owner: unitKey, top: st });
  };
  const ready = unit !== null && bytes !== null && status === null;
  // Sélection d'un autre élément, octets arrivés, vue mesurée : octets de l'élément amenés en vue.
  const first = range?.first ?? null;
  useEffect(() => {
    if (first !== null && ready) show(first);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- seulement au changement d'élément ou de vue
  }, [first, unitKey, node, ready, viewport]);

  const byteAt = (rel: number): number | null => (ready && unit !== null && bytes !== null ? (bytes[unit.auOffset + rel] ?? null) : null);
  const cellId = (rel: number): string => `${baseId}-b${rel}`;

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (!ready || length === 0) return;
    let to: number;
    switch (e.key) {
      case "ArrowRight":
        to = active + 1;
        break;
      case "ArrowLeft":
        to = active - 1;
        break;
      case "ArrowDown":
        to = active + PER_ROW;
        break;
      case "ArrowUp":
        to = active - PER_ROW;
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = length - 1;
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        onPick(active);
        return;
      default:
        return;
    }
    e.preventDefault();
    const b = Math.max(0, Math.min(length - 1, to));
    setActiveState({ owner: unitKey, byte: b });
    show(b);
  };

  // En-tête : élément, bits et octets surlignés.
  let summary = "";
  if (unit !== null && node !== null && range !== null) {
    summary = t("hex-selection", {
      name: node.name,
      first: n(node.bit_offset),
      last: n(node.bit_offset + node.bit_len - 1),
      from: hex(unit.auOffset + range.first, 2),
      to: hex(unit.auOffset + range.last, 2),
    });
  } else if (node !== null) {
    summary = t("hex-selection-empty", { name: node.name });
  }

  // Bits de l'élément, octet par octet (au plus `MAX_BIT_BYTES` octets ; au-delà, dit).
  let bitStrip: ReactNode = null;
  if (showBits && ready && unit !== null && node !== null && range !== null) {
    const span = range.last - range.first + 1;
    if (span > MAX_BIT_BYTES) {
      bitStrip = (
        <p className="hx-bits-note" data-testid="hex-bits-note">
          {t("hex-bits-too-long", { n: span, count: n(span), max: MAX_BIT_BYTES })}
        </p>
      );
    } else {
      const items: JSX.Element[] = [];
      for (let rel = range.first; rel <= range.last; rel++) {
        const v = byteAt(rel);
        const emu = unwrappedByteOf(rel, unit.emulation) === null;
        const bits = bitsInByte(node.bit_offset, node.bit_len, rel, unit.emulation);
        items.push(
          <span key={rel} className="hx-bits-byte" data-testid="hex-bits-byte" data-addr={unit.auOffset + rel} data-emulation={emu || undefined}>
            <span className="hx-bits-addr">{hex(unit.auOffset + rel, 2)}</span>
            {Array.from({ length: 8 }, (_, b) => (
              <span key={b} className={bits.includes(b) ? "hx-bit hx-bit-on" : "hx-bit"} data-testid="hex-bit" data-marked={bits.includes(b)}>
                {v === null ? "·" : (v >> (7 - b)) & 1}
              </span>
            ))}
          </span>,
        );
      }
      bitStrip = (
        <div className="hx-bits" data-testid="hex-bits" aria-label={t("hex-bits-label")}>
          {items}
        </div>
      );
    }
  }

  // Lignes visibles.
  const visible: JSX.Element[] = [];
  if (ready && unit !== null) {
    for (let r = win.first; r <= win.last; r++) {
      const cells: JSX.Element[] = [];
      let ascii = "";
      for (let c = 0; c < PER_ROW; c++) {
        const rel = r * PER_ROW + c;
        if (rel >= length) break;
        const v = byteAt(rel) ?? 0;
        const emu = unwrappedByteOf(rel, unit.emulation) === null;
        const sel = marked(rel);
        ascii += v >= 32 && v < 127 ? String.fromCharCode(v) : "·";
        const classes = ["hx-byte"];
        if (sel) classes.push("hx-sel");
        if (emu) classes.push("hx-emu");
        if (rel === active) classes.push("hx-active");
        if (c === 7) classes.push("hx-gap");
        cells.push(
          <span
            key={c}
            id={cellId(rel)}
            role="gridcell"
            aria-selected={sel}
            className={classes.join(" ")}
            data-testid="hex-byte"
            data-addr={unit.auOffset + rel}
            data-selected={sel}
            data-emulation={emu || undefined}
            onClick={() => {
              setActiveState({ owner: unitKey, byte: rel });
              onPick(rel);
            }}
          >
            {hex(v, 2).slice(2)}
          </span>,
        );
      }
      visible.push(
        <div key={r} role="row" className="hx-row" style={{ top: win.top + (r - win.first) * ROW_H }}>
          <span className="hx-addr">{hex(base + unit.auOffset + r * PER_ROW, 8)}</span>
          <span className="hx-cells">{cells}</span>
          <span className="hx-ascii" aria-hidden="true">
            {ascii}
          </span>
        </div>,
      );
    }
  }

  const activeValue = byteAt(active);
  const activeDesc =
    ready && unit !== null && activeValue !== null
      ? t(unwrappedByteOf(active, unit.emulation) === null ? "hex-active-emulation" : "hex-active", {
          addr: hex(base + unit.auOffset + active, 2),
          value: hex(activeValue, 2),
          bits: activeValue.toString(2).padStart(8, "0"),
        })
      : "";
  const [focused, setFocused] = useState(false);

  return (
    <section className="hx" aria-label={title ?? t("hex-title")} data-testid="hex-view">
      <div className="hx-head">
        <span className="hx-title">{title ?? t("hex-title")}</span>
        <span className="hx-summary" data-testid="hex-summary">
          {summaryText ?? summary}
        </span>
        <span className="hx-spacer" />
        <span className="hx-legend">{legend ?? t("hex-legend")}</span>
      </div>
      {bitStrip}
      {status === null && missing > 0 && unit !== null && (
        <p className="hx-short" role="note" data-testid="hex-short">
          {t("hex-short", { n: missing, count: formatInt(missing, l), shown: formatInt(length, l), total: formatInt(unit.length, l) })}
        </p>
      )}
      {status !== null ? (
        <div className="hx-status" data-testid="hex-status">
          {status}
        </div>
      ) : (
        <>
          <Tooltip content={t("hex-grid-tip")} hover={false}>
            <div
              ref={attach}
              role="grid"
              aria-label={t("hex-grid-label")}
              aria-activedescendant={ready && length > 0 ? cellId(active) : undefined}
              aria-describedby={`${baseId}-desc`}
              tabIndex={0}
              className="hx-scroller"
              data-testid="hex-grid"
              onKeyDown={onKeyDown}
              onFocus={() => setFocused(true)}
              onBlur={() => setFocused(false)}
              onScroll={(e) => setScroll({ owner: unitKey, top: e.currentTarget.scrollTop })}
            >
              <div className="hx-sizer" style={{ height: win.height }}>
                {visible}
              </div>
            </div>
          </Tooltip>
          <div id={`${baseId}-desc`} className="hx-desc" data-testid="hex-active-desc" hidden={!focused}>
            {activeDesc}
          </div>
        </>
      )}
    </section>
  );
}
