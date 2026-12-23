// Carte des octets (G1) et entrelacement des pistes (G2) d'une portée ISO BMFF (BoxMap.dc.html,
// UI.BOX.01, D8) : bande des boîtes de 1er niveau dans l'ordre des offsets (largeur en racine de la
// taille, `mdat` à largeur fixe avec cassure, largeur minimale des petites boîtes), étages (filles)
// le long du chemin sélectionné — un seul dans le bandeau (`mode="band"`), tous dans la carte
// entière (`"full"`) —, LED et losanges d'événement au-dessus de la boîte dessinée la plus profonde
// qui les porte (l'ancêtre visible d'une boîte non dessinée : LED agrégée du moteur). Remplissage par
// famille (`--box-*`) ; reconnue = contour de la famille, inconnue = neutre, déborde = contour `--err`.
//
// Lecture bornée : `box_map` rend la bande et un étage par boîte du chemin, au plus `MAX_BOX_PAGE`
// boîtes chacun (`truncated` dit la coupe) ; `interleave` rend des tranches de `INTERLEAVE_SLICE_S`
// (G2, MP4 non fragmenté, jamais en largeur de portable). Rien n'est lu tant que la carte est repliée.
import { MAX_BOX_PAGE, type BoxMap as BoxMapValue, type BoxMapBlock, type BoxScopeRef, type Interleave, type SessionId } from "@contract";
import { useEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { formatHex } from "../../format/pid";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { familyOf, LED_OF_SEVERITY, pathKey, type BoxFamily } from "../BoxTree/boxes";
import { BOX_SHORTCUTS } from "../BoxTree/BoxTree";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led } from "../Led/Led";
import { timecode } from "../SegmentsView/format";
import { Tooltip } from "../Tooltip/Tooltip";
import "./BoxMap.css";

/** Boîte sélectionnée dans l'arbre : son chemin, et si elle a des filles (son étage est dessiné). */
export interface MapSelection {
  path: readonly number[];
  hasChildren: boolean;
}

export interface BoxMapProps {
  session: SessionId;
  scope: BoxScopeRef;
  /** Nom de la portée (fichier, segment) dans l'en-tête. */
  name: string;
  /** `band` : bandeau au-dessus de l'arbre (un étage) ; `full` : carte entière (tous les étages). */
  mode?: "band" | "full";
  /** Largeur de portable : carte réduite, sans G2. */
  compact?: boolean;
  /** G2 (MP4 non fragmenté). */
  interleave?: boolean;
  selected: MapSelection | null;
  onPick: (path: number[]) => void;
  /** Bandeau replié (en-tête seul) ; `onFold` : bouton de repli. */
  folded?: boolean;
  onFold?: () => void;
}

/** Bloc placé : en % de la largeur de la bande. */
export interface Span {
  x: number;
  w: number;
}

/**
 * Largeurs de blocs côte à côte dans `x..x + w` (en %) : chacun proportionnel à sa taille (ou à sa
 * racine, `sqrt`), les grands (`big`, le `mdat`) à une part fixe `big` de l'étendue (0,66 au plus
 * à eux tous), chacun au moins `min` (en %, partagé également si la place manque).
 */
export function layoutBlocks(sizes: readonly number[], big: readonly boolean[], o: { x: number; w: number; min: number; big: number; sqrt: boolean }): Span[] {
  const n = sizes.length;
  if (n === 0) return [];
  const nb = big.filter(Boolean).length;
  const cap = nb === 0 ? 0 : nb === n ? 1 / n : Math.min(o.big, 0.66 / nb);
  const room = 1 - cap * nb;
  const raw = sizes.map((s, i) => (big[i] === true ? 0 : o.sqrt ? Math.sqrt(Math.max(0, s)) : Math.max(0, s)));
  const others = n - nb;
  const minF = others === 0 ? 0 : Math.min(o.min / o.w, room / others);
  // Remplissage : les blocs sous le minimum le prennent, les autres se partagent le reste.
  const atMin = new Array<boolean>(n).fill(false);
  let ws: number[] = [];
  for (let pass = 0; pass <= n; pass++) {
    const fixed = atMin.filter(Boolean).length;
    const rest = room - fixed * minF;
    const sum = raw.reduce((a, r, i) => (big[i] === true || atMin[i] === true ? a : a + r), 0);
    const free = others - fixed;
    ws = raw.map((r, i) => (big[i] === true ? cap : atMin[i] === true ? minF : sum > 0 ? (r / sum) * rest : rest / Math.max(1, free)));
    let changed = false;
    ws.forEach((w, i) => {
      if (big[i] !== true && atMin[i] !== true && w < minF - 1e-12) {
        atMin[i] = true;
        changed = true;
      }
    });
    if (!changed) break;
  }
  let x = o.x;
  return ws.map((f) => {
    const s = { x, w: f * o.w };
    x += s.w;
    return s;
  });
}

/** Cellule dessinée : bloc, place, rangée (0 : bande). */
interface Cell {
  block: BoxMapBlock;
  span: Span;
  level: number;
  compressed: boolean;
  overflow: boolean;
}

/** Chemin des étages demandés : la boîte de 1er niveau (bandeau), ou tous les conteneurs (carte entière). */
export function chainOf(sel: MapSelection | null, mode: "band" | "full"): number[] {
  if (sel === null || sel.path.length === 0) return [];
  const containers = sel.hasChildren ? [...sel.path] : sel.path.slice(0, -1);
  return mode === "band" ? containers.slice(0, 1) : containers;
}

const FAMILY_ORDER: readonly BoxFamily[] = ["file", "meta", "track", "frag", "event", "protect", "media", "none"];
const same = (a: readonly number[], b: readonly number[]): boolean => a.length === b.length && a.every((v, i) => v === b[i]);
const isPrefix = (p: readonly number[], of: readonly number[]): boolean => p.length < of.length && p.every((v, i) => v === of[i]);

export function BoxMap({ session, scope, name, mode = "band", compact = false, interleave = false, selected, onPick, folded = false, onFold }: BoxMapProps): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const failureText = useFailureText();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const full = mode === "full";
  const chain = chainOf(selected, mode);
  const chainKey = pathKey(chain);
  const scopeKey = JSON.stringify(scope);

  // Carte lue (gardée pendant la lecture du chemin suivant : la bande ne clignote pas).
  const [read, setRead] = useState<{ scope: string; key: string; map: BoxMapValue | null; error: Failure | null } | null>(null);
  useEffect(() => {
    if (folded) return;
    const ctrl = new AbortController();
    const path = chainKey === "" ? [] : chainKey.split("/").map(Number);
    client.query("box_map", { session, scope, path }, { signal: ctrl.signal }).then(
      (map) => setRead({ scope: scopeKey, key: chainKey, map, error: null }),
      (e: unknown) => {
        if (!isAbort(e) && !ctrl.signal.aborted) setRead({ scope: scopeKey, key: chainKey, map: null, error: asFailure(e) });
      },
    );
    return () => ctrl.abort();
    // `scope` suit `scopeKey` (objet recréé par l'appelant).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, session, scopeKey, chainKey, folded]);
  const current = read !== null && read.scope === scopeKey ? read : null;
  const map = current?.map ?? null;

  // Entrelacement (G2) : une lecture réussie par session ; un échec se relit (« Réessayer », ou en
  // dépliant la carte).
  const wantG2 = interleave && !compact && !folded;
  const [g2, setG2] = useState<{ session: SessionId; value: Interleave | null; error: Failure | null } | null>(null);
  const haveG2 = g2 !== null && g2.session === session;
  const g2Ok = haveG2 && g2.error === null;
  const [tries, setTries] = useState(0);
  useEffect(() => {
    if (!wantG2 || g2Ok) return;
    const ctrl = new AbortController();
    client.query("interleave", { session }, { signal: ctrl.signal }).then(
      (value) => setG2({ session, value, error: null }),
      (e: unknown) => {
        if (!isAbort(e) && !ctrl.signal.aborted) setG2({ session, value: null, error: asFailure(e) });
      },
    );
    return () => ctrl.abort();
  }, [client, session, wantG2, g2Ok, tries]);

  const cells = useMemo(() => (map === null ? [] : placeCells(map, chain, full)), [map, chainKey, full]); // eslint-disable-line react-hooks/exhaustive-deps

  // Tabulation itinérante : un seul arrêt pour la carte (la boîte sélectionnée, sinon la 1re de la
  // bande, ou la dernière parcourue au clavier) ; ← → Début Fin dans une rangée, ↑ ↓ entre rangées,
  // Entrée ou Espace sélectionne.
  const [roving, setRoving] = useState<string | null>(null);
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  const drawnKeys = new Set(cells.map((c) => pathKey(c.block.path)));
  const selKey = selected === null ? null : pathKey(selected.path);
  const stop = roving !== null && drawnKeys.has(roving) ? roving : selKey !== null && drawnKeys.has(selKey) ? selKey : cells[0] === undefined ? null : pathKey(cells[0].block.path);
  const onCellKey = (e: KeyboardEvent<HTMLButtonElement>, c: Cell): void => {
    const row = cells.filter((k) => k.level === c.level);
    const i = row.indexOf(c);
    const centre = c.span.x + c.span.w / 2;
    const nearest = (list: Cell[]): Cell | undefined =>
      list.reduce<Cell | undefined>((best, k) => (best === undefined || Math.abs(k.span.x + k.span.w / 2 - centre) < Math.abs(best.span.x + best.span.w / 2 - centre) ? k : best), undefined);
    let to: Cell | undefined;
    switch (e.key) {
      case "ArrowRight":
        to = row[Math.min(row.length - 1, i + 1)];
        break;
      case "ArrowLeft":
        to = row[Math.max(0, i - 1)];
        break;
      case "Home":
        to = row[0];
        break;
      case "End":
        to = row.at(-1);
        break;
      case "ArrowUp":
        to = cells.find((k) => k.level === c.level - 1 && isPrefix(k.block.path, c.block.path)) ?? nearest(cells.filter((k) => k.level === c.level - 1));
        break;
      case "ArrowDown": {
        const below = cells.filter((k) => k.level === c.level + 1);
        to = below.find((k) => isPrefix(c.block.path, k.block.path)) ?? nearest(below);
        break;
      }
      case "Enter":
      case " ":
        e.preventDefault();
        onPick([...c.block.path]);
        return;
      default:
        return;
    }
    e.preventDefault();
    if (to === undefined) return;
    const k = pathKey(to.block.path);
    setRoving(k);
    buttons.current.get(k)?.focus();
  };
  const digits = scope.type === "file" ? 8 : 6;

  const header = (
    <div className="bm-head">
      {onFold !== undefined && (
        <Tooltip content={t("boxmap-fold-tip")} shortcut={BOX_SHORTCUTS.map}>
          <button type="button" className="bm-fold" aria-expanded={!folded} aria-label={t(folded ? "boxmap-unfold" : "boxmap-fold")} onClick={onFold}>
            <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ transform: folded ? "rotate(-90deg)" : undefined }}>
              <path d="M6 9l6 6 6-6" />
            </svg>
          </button>
        </Tooltip>
      )}
      <span className="bm-title">{t("boxmap-title")}</span>
      <span className="bm-file mono">{map === null ? name : t("boxmap-file", { name, size: formatBytes(map.total, l) })}</span>
      {!folded && cells.some((c) => c.compressed) && (
        <Tooltip content={t("boxmap-scale-tip")}>
          <span className="bm-scale">
            <svg width="14" height="10" viewBox="0 0 14 10" aria-hidden="true">
              <path d="M1 9L4 1M7 9L10 1" stroke="currentColor" strokeWidth="1.3" fill="none" />
            </svg>
            {t("boxmap-scale")}
          </span>
        </Tooltip>
      )}
      {!folded && map?.truncated === true && (
        <Tooltip content={t("boxmap-truncated-tip", { n: formatInt(MAX_BOX_PAGE, l) })}>
          <span className="bm-truncated" data-testid="boxmap-truncated">
            {t("boxmap-truncated", { n: formatInt(MAX_BOX_PAGE, l) })}
          </span>
        </Tooltip>
      )}
      <span className="bm-spacer" />
      {!folded &&
        FAMILY_ORDER.filter((f) => cells.some((c) => familyOf(c.block.kind) === f)).map((f) => (
          <span key={f} className="bm-legend" title={t("boxmap-fam-tip")}>
            <span aria-hidden="true" className={`bm-swatch bm-cell--${f}`} />
            {t(`boxmap-fam-${f}`)}
          </span>
        ))}
    </div>
  );

  if (folded) {
    return (
      <div className="bm bm--folded" data-testid="boxmap">
        {header}
      </div>
    );
  }

  // Géométrie des rangées (maquette) : épingles, bande, étages, repères.
  const pinH = 13;
  const stripH = full ? 30 : 22;
  const rowH = full ? 20 : 16;
  const levels = cells.reduce((m, c) => Math.max(m, c.level), 0);
  const yOf = (level: number): number => (level === 0 ? pinH : pinH + stripH + 3 + (level - 1) * (rowH + 2));
  const ticksY = cells.length === 0 ? pinH + stripH + 3 : yOf(levels) + (levels === 0 ? stripH : rowH) + 3;
  const selPath = selected?.path ?? [];

  // Épingles : LED et événements de la boîte dessinée la plus profonde (une boîte dont l'étage est
  // dessiné cède sa LED à la fille qui la porte).
  const expanded = (c: Cell): Cell[] => cells.filter((k) => k.level === c.level + 1 && same(k.block.path.slice(0, -1), c.block.path));
  const pins: JSX.Element[] = [];
  for (const c of cells) {
    const kids = expanded(c);
    const k = pathKey(c.block.path);
    const at = { left: `${c.span.x + c.span.w / 2}%` };
    if (c.block.led !== null && !kids.some((x) => x.block.led !== null)) {
      const state = LED_OF_SEVERITY[c.block.led];
      pins.push(
        <span key={`l${k}`} className="bm-pin" style={at} data-testid="boxmap-led" data-path={k} title={t("boxmap-led", { kind: c.block.kind })}>
          <Led state={state} size={11} label={t("boxmap-led", { kind: c.block.kind })} />
        </span>,
      );
    }
    if (c.block.events > 0 && !kids.some((x) => x.block.events > 0)) {
      const label = t("boxmap-evt", { kind: c.block.kind, count: c.block.events, n: formatInt(c.block.events, l) });
      pins.push(
        <span key={`e${k}`} className="bm-pin bm-pin--evt" style={at} data-testid="boxmap-evt" data-path={k} title={label}>
          <svg role="img" aria-label={label} width="10" height="10" viewBox="0 0 12 12">
            <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
          </svg>
        </span>,
      );
    }
  }

  // Repères : offset au début des blocs assez larges de la bande, taille totale à droite.
  const ticks: { x: number; label: string; end: boolean }[] = [];
  let lastX = -100;
  for (const c of cells) {
    if (c.level !== 0) continue;
    if ((ticks.length === 0 || c.span.w >= 7) && c.span.x - lastX >= 7 && c.span.x <= 88) {
      ticks.push({ x: c.span.x, label: formatHex(c.block.offset, digits, upper), end: false });
      lastX = c.span.x;
    }
  }
  if (map !== null) ticks.push({ x: 100, label: formatBytes(map.total, l), end: true });

  return (
    <div className={full ? "bm bm--full" : "bm"} data-testid="boxmap">
      {header}
      {current !== null && current.error !== null && map === null ? (
        <p className="bm-status" role="status">
          {t("boxmap-error", { reason: failureText(current.error).message })}
        </p>
      ) : map === null ? (
        <p className="bm-status">{t("boxmap-loading")}</p>
      ) : (
        <div role="group" aria-label={t("boxmap-title")} className="bm-map" style={{ height: ticksY + 14 }}>
          {pins}
          {cells.map((c) => {
            const k = pathKey(c.block.path);
            const fam = familyOf(c.block.kind);
            const isSel = same(c.block.path, selPath);
            const onPath = isPrefix(c.block.path, selPath);
            const size = formatInt(c.block.size, l);
            const offset = formatHex(c.block.offset, digits, upper);
            const tip = t(c.compressed ? "boxmap-cell-tip-compressed" : "boxmap-cell-tip", { kind: c.block.kind, offset, size });
            const cls = [
              "bm-cell",
              `bm-cell--${fam}`,
              c.block.known === "recognized" ? "box-cell--recognized" : c.block.known === "unknown" ? "box-cell--unknown" : null,
              c.overflow ? "box-cell--truncated" : null,
              onPath ? "bm-cell--path" : null,
              isSel ? "bm-cell--sel" : null,
            ]
              .filter((x) => x !== null)
              .join(" ");
            const h = c.level === 0 ? stripH : rowH;
            return (
              <button
                key={k}
                ref={(el) => {
                  if (el === null) buttons.current.delete(k);
                  else buttons.current.set(k, el);
                }}
                type="button"
                tabIndex={k === stop ? 0 : -1}
                className={cls}
                style={{ top: yOf(c.level), height: h, left: `${c.span.x}%`, width: `${c.span.w}%` }}
                title={tip}
                aria-label={tip}
                aria-pressed={isSel}
                data-testid="boxmap-cell"
                data-kind={c.block.kind}
                data-path={k}
                data-level={c.level}
                data-onpath={onPath || undefined}
                onClick={() => {
                  setRoving(k);
                  onPick([...c.block.path]);
                }}
                onKeyDown={(e) => onCellKey(e, c)}
              >
                <span className="bm-label" translate="no">
                  {c.block.kind}
                </span>
                {c.span.w >= 9 && <span className="bm-sub">{formatBytes(c.block.size, l)}</span>}
                {c.compressed && c.span.w >= 2 && (
                  <svg className="bm-break" data-testid="boxmap-break" aria-hidden="true" width="12" height={h} viewBox="0 0 12 20" preserveAspectRatio="none">
                    <path d="M2 0L6 7L2 13L6 20M7 0L11 7L7 13L11 20" />
                  </svg>
                )}
              </button>
            );
          })}
          <div className="bm-ticks mono" data-testid="boxmap-ticks" style={{ top: ticksY }}>
            {ticks.map((tk, i) => (
              <span key={i} className={tk.end ? "bm-tick bm-tick--end" : "bm-tick"} style={{ left: `${tk.x}%` }}>
                {tk.label}
              </span>
            ))}
          </div>
        </div>
      )}
      {wantG2 && haveG2 && <Interleaving value={g2.value} error={g2.error} onRetry={() => setTries((n) => n + 1)} />}
      {full && (
        <div className="bm-notes">
          {(
            [
              ["decoded", "bm-cell--track"],
              ["recognized", "bm-note--recognized"],
              ["unknown", "bm-note--unknown"],
              ["fault", "bm-note--fault"],
            ] as const
          ).map(([k, cls]) => (
            <span key={k} className="bm-legend">
              <span aria-hidden="true" className={`bm-swatch bm-swatch--note ${cls}`} />
              {t(`boxmap-note-${k}`)}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

/** Cellules de la bande et des étages du chemin `chain` (un étage n'est dessiné que sous son parent). */
function placeCells(map: BoxMapValue, chain: readonly number[], full: boolean): Cell[] {
  const out: Cell[] = [];
  const place = (blocks: readonly BoxMapBlock[], span: Span, level: number, end: number, total: number): Cell[] => {
    const sorted = [...blocks].sort((a, b) => a.offset - b.offset);
    const top = level === 0;
    const big = sorted.map((b) => top && b.kind === "mdat");
    const spans = layoutBlocks(
      sorted.map((b) => b.size),
      big,
      { x: span.x, w: span.w, min: top ? 2.4 : 1.4, big: 0.36, sqrt: top },
    );
    return sorted.map((block, i) => {
      const s = spans[i] ?? { x: span.x, w: 0 };
      const cell = {
        block,
        span: s,
        level,
        compressed: big[i] === true && total > 0 && block.size / total > s.w / 100 + 1e-9,
        overflow: block.offset + block.size > end,
      };
      out.push(cell);
      return cell;
    });
  };
  let row = place(map.top, { x: 0, w: 100 }, 0, map.total, map.total);
  const depth = full ? chain.length : Math.min(1, chain.length);
  for (let k = 0; k < depth && k < map.levels.length; k++) {
    const parentPath = chain.slice(0, k + 1);
    const parent = row.find((c) => same(c.block.path, parentPath));
    const kids = map.levels[k] ?? [];
    // Étage d'un autre chemin (lecture précédente) : pas sous ce parent.
    if (parent === undefined || kids.some((b) => !same(b.path.slice(0, -1), parentPath))) break;
    row = place(kids, parent.span, k + 1, parent.block.offset + parent.block.size, map.total);
  }
  return out;
}

/** Entrelacement des pistes (G2) : une colonne par tranche, hauteur de chaque piste par sa part d'octets. */
function Interleaving({ value, error, onRetry }: { value: Interleave | null; error: Failure | null; onRetry: () => void }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const tracks = useMemo(() => {
    const ids = new Set<number>();
    for (const s of value?.slices ?? []) for (const [id] of s.bytes) ids.add(id);
    return [...ids].sort((a, b) => a - b);
  }, [value]);
  const colour = (id: number): string => `bm-track-${(tracks.indexOf(id) % 3) + 1}`;
  return (
    <div role="group" aria-label={t("boxmap-g2")} className="bm-g2" data-testid="boxmap-g2">
      <div className="bm-head">
        <span className="bm-title">{t("boxmap-g2")}</span>
        {value !== null && <span className="bm-g2-sub">{t("boxmap-g2-sub", { slice: formatInt(value.slice_s, l) })}</span>}
        {value?.truncated === true && <span className="bm-truncated">{t("boxmap-g2-truncated")}</span>}
        <span className="bm-spacer" />
        {tracks.map((id) => (
          <span key={id} className="bm-legend">
            <span aria-hidden="true" className={`bm-swatch ${colour(id)}`} />
            <span data-testid="boxmap-track">{t("boxmap-g2-track", { id })}</span>
          </span>
        ))}
      </div>
      {error !== null ? (
        <p className="bm-status" role="status">
          {failureText(error).message}{" "}
          <button type="button" className="bm-retry" onClick={onRetry}>
            {t("action-retry")}
          </button>
        </p>
      ) : value === null || value.slices.length === 0 ? (
        <p className="bm-status">{t("boxmap-g2-none")}</p>
      ) : (
        <div className="bm-g2-cols">
          {value.slices.map((s) => {
            const sum = s.bytes.reduce((a, [, b]) => a + b, 0);
            const from = timecode(s.start_s);
            const to = timecode(s.start_s + value.slice_s);
            const parts = s.bytes.map(([id, b]) => t("boxmap-g2-part", { id, size: formatBytes(b, l) })).join(" · ");
            return (
              <span
                key={s.start_s}
                className="bm-g2-col"
                data-testid="boxmap-slice"
                title={sum === 0 ? t("boxmap-g2-slice-empty", { from, to }) : t("boxmap-g2-slice-tip", { from, to, parts })}
              >
                {sum > 0 && s.bytes.map(([id, b]) => <span key={id} className={`bm-g2-part ${colour(id)}`} data-track={id} style={{ height: `${(b / sum) * 100}%` }} />)}
              </span>
            );
          })}
        </div>
      )}
    </div>
  );
}
