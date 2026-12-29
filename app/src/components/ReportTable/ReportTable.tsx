// Rapport (Report.dc.html) : messages de la session en six colonnes — Type (LED et libellé), Famille,
// Sous-famille, Image (index de présentation), Position (octet), Description rendue à l'affichage
// dans la langue courante (RPT.TABLE.01). Compteurs cliquables qui filtrent par gravité, filtres par
// famille et sous-famille (menu à cases pour la famille Vidéo, UI.CONF.REPORT.01 ; champ libre sinon), recherche dans les descriptions (RPT.FILTER.01). Messages identiques
// (même message, même PID) regroupés en lignes dépliables, regroupement désactivable (RPT.GROUP.01).
// Double-clic ou Entrée : l'image du message devient l'image courante de toutes les vues (RPT.NAV.01).
// Liste virtualisée et lue par pages (RPT.SCALE.01, voir `pages.ts` et `useReportRows.ts`). Export
// du rapport filtré par `ExportDialog` (RPT.EXPORT.01). Un message demandé par une autre vue
// (« Voir dans le rapport ») y est sélectionné (`useReveal`). Un message dont le contrôle lit l'heure
// d'arrivée (estimée d'après les PCR) porte « ≈ » devant sa description (RPT.ARRIVAL.01).
// Contenu OTT (RPT.POS.01, HLS.RECON.07) : la position d'un message de manifeste est « playlist ·
// ligne N », lien vers la vue Manifeste à cette ligne (clic, double-clic ou Entrée sur le message) ;
// un message d'un segment reconstitué porte la marque « R ». Un compteur de la marge de la vue
// Manifeste filtre le rapport sur sa ligne (critère `manifest` du moteur, `reportLine` du store) : les
// autres filtres de l'écran sont levés, une pastille « ligne N de <playlist> » le montre et le retire
// (clic, Entrée, Espace, Suppr ou Retour arrière ; le focus passe alors à la première pastille de
// gravité). Le texte de la pastille est celui que l'export rappelle (numéro groupé, nom court de la
// playlist). Le compteur de la marge compte aussi les occurrences en sourdine : le rapport filtré les
// dit (« N en sourdine », ou un état vide qui les nomme), jamais « aucun message ».
//
// Une lecture en cours ou en échec n'est jamais présentée comme « aucun message » ; la coupe des
// groupes au-delà de `MAX_GROUPS` est dite.
import { useViewport } from "../../hooks/useViewport";
import { MAX_PAGE, type BoxPosView, type Event, type FamilyName, type ManifestPos, type ReportCounts, type ReportFilter, type ReportGroup, type ReportRow, type Severity } from "@contract";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type JSX,
  type KeyboardEvent,
} from "react";
import { asFailure } from "../../api/errors";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { useRootData } from "../../theme";
import { beginNavigation, goToFrame } from "../../store/goto";
import { EmptyState, LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { ExportDialog } from "../ExportDialog/ExportDialog";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { PANEL_SHORTCUTS } from "../TitleBar/TitleBar";
import { playlistName } from "../ManifestView/manifest";
import { isDash } from "../StructureTree/dash";
import { shortBoxPath } from "../BoxTree/boxes";
import { formatHex } from "../../format/pid";
import type { StructureNode } from "@contract";
import { Tooltip } from "../Tooltip/Tooltip";
import { CheckNotice, NoMessage } from "./CheckNotice";
import { expandable, groupKey, layoutOf, scrollTopFor, scrollTopForDetail, windowFor } from "./pages";
import { useReportRows, type Segment, type WantedRows } from "./useReportRows";
import { SubfamilyFilter, type VideoSub, videoSubFamilies } from "./SubfamilyFilter";
import { isTiming, seeInTiming } from "./seeInTiming";
import { useReveal } from "./useReveal";
import "./ReportTable.css";

const SEVERITIES: readonly Severity[] = ["error", "warning", "info"];
const FAMILIES: readonly FamilyName[] = ["file", "transport", "video", "decode", "tr101290", "syntax", "hls", "mp4", "dash"];
const LED_OF: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };
const COUNT_OF: Record<Severity, keyof Pick<ReportCounts, "errors" | "warnings" | "infos">> = {
  error: "errors",
  warning: "warnings",
  info: "infos",
};
/** Sous-familles à libellé (`report-sub-<famille>-<nom en minuscules>`) ; les autres ont leur nom. */
const NAMED_SUBS: Partial<Record<FamilyName, readonly string[]>> = {
  video: ["timing", "buffer", "order", "profile", "level", "output", "systems", "dvb", "hdr", "pass"],
  mp4: ["Structure", "Samples", "Fragments", "Cmaf", "Declared"],
  dash: [
    "Mpd",
    "Period",
    "Addressing",
    "SegmentTimeline",
    "Profile",
    "Reachability",
    "Alignment",
    "Declared",
    "Events",
    "Protection",
    "Live",
  ],
};
/** Hauteur d'une ligne (`--row-h` de tokens.css), si le style ne la donne pas (jsdom). */
const ROW_H = 22;
/** Raccourci de l'export du rapport (Report.dc.html). */
export const EXPORT_SHORTCUT = "Ctrl+Shift+R";



/** Ligne de la liste : rang `row` d'un segment, ligne simple, en-tête de groupe ou membre. */
interface Item {
  seg: Segment;
  row: number;
  kind: "row" | "head" | "member";
  group: ReportGroup | null;
}

function rowHeightOf(el: HTMLElement | null): number {
  if (el === null) return ROW_H;
  const v = parseFloat(getComputedStyle(el).getPropertyValue("--row-h"));
  return Number.isFinite(v) && v > 0 ? v : ROW_H;
}

/** Contenu OTT du rapport (fourni par la coque) ; absent hors manifeste. */
export interface ReportOtt {
  /** Nœud du manifeste : noms des playlists de la colonne Position. */
  manifest: StructureNode;
  /** Segments reconstitués (rangs dans la table) de la variante analysée. */
  reconstructed: ReadonlySet<number>;
  /** Ouvre la vue Manifeste à la position d'un message. */
  openManifest: (pos: ManifestPos) => void;
}

export function ReportTable({ onHide, ott = null, folded = false }: { onHide?: () => void; ott?: ReportOtt | null; /** Gardé, mais replié : ses raccourcis se taisent. */ folded?: boolean }): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const failureText = useFailureText();
  const client = useClient();
  const store = useAppStore();
  const baseId = useId();

  const sid = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const running = useApp((s) =>
    Object.values(s.jobs).some(
      (j) => (j.state === "running" || j.state === "pending") && ["index", "transport", "syntax_check", "timing", "buffers"].includes(j.kind),
    ),
  );
  const session = ready ? sid : null;

  // Filtres de l'écran.
  const [severities, setSeverities] = useState<readonly Severity[]>([]);
  const [family, setFamily] = useState<FamilyName | "">("");
  const [subFamily, setSubFamily] = useState("");
  /** Sous-familles décochées de la famille Vidéo. */
  const [videoOff, setVideoOff] = useState<ReadonlySet<VideoSub>>(new Set());
  const [text, setText] = useState("");
  const [grouped, setGrouped] = useState(true);
  const [attempt, setAttempt] = useState(0);
  /**
   * Dialogue d'export ouvert : sa session et sa portée à l'ouverture. Tant que cette session est la
   * courante, la portée suit l'écran ; après un changement de fichier (export en cours), elle reste
   * celle de la session d'origine.
   */
  const [exporting, setExporting] = useState<{
    session: number;
    filter: ReportFilter;
    count: number;
    running: boolean;
  } | null>(null);
  const [notice, setNotice] = useState<{ session: number; text: string } | null>(null);

  // Filtre par ligne de manifeste (vue Manifeste) : une nouvelle pose lève les autres filtres.
  const reportLine = useApp((s) => s.reportLine);
  const line = session === null ? null : (reportLine?.pos ?? null);
  const [seenLine, setSeenLine] = useState<number | null>(null);
  if (reportLine !== null && reportLine.nonce !== seenLine) {
    setSeenLine(reportLine.nonce);
    setSeverities([]);
    setFamily("");
    setSubFamily("");
    setVideoOff(new Set());
    setText("");
  }
  const chipsRef = useRef<HTMLDivElement | null>(null);
  /** Retire le filtre par ligne ; le focus, s'il était sur la pastille, passe à la première pastille de gravité. */
  const removeLine = (pill: HTMLElement | null): void => {
    const had = pill !== null && pill.contains(document.activeElement);
    store.setState({ reportLine: null });
    if (had) chipsRef.current?.querySelector<HTMLButtonElement>("button")?.focus();
  };

  /** Libellé d'une sous-famille ; son nom si le catalogue n'en a pas. */
  const subLabel = useCallback(
    (fam: FamilyName | null, raw: string): string => {
      const id = `report-sub-${fam}-${raw.toLowerCase()}`;
      const text = t(id);
      return text === id ? raw : text;
    },
    [t],
  );
  const mpd = isDash(ott?.manifest ?? null);
  /** Filtre sans les gravités : celui des compteurs des puces. */
  const base = useMemo<ReportFilter>(() => {
    const f: ReportFilter = {};
    if (line !== null) f.manifest = line;
    if (family !== "") f.families = [family];
    const video = family === "video" ? videoSubFamilies(videoOff) : null;
    if (video !== null) f.sub_families = video;
    const sub = family === "video" ? "" : subFamily.trim();
    if (sub !== "") {
      // Libellé d'une sous-famille, dans sa famille ; nom du moteur tel quel, sauf s'il est aussi le libellé
      // d'une autre (« Profile ») ou, dans un MPD, le nom brut d'une autre famille (« Declared »).
      const named = Object.entries(NAMED_SUBS).flatMap(([fam, raws]) => raws.map((raw) => ({ fam: fam as FamilyName, raw })));
      const labelled = named.filter((x) => (family === "" || x.fam === family) && subLabel(x.fam, x.raw).toLowerCase() === sub.toLowerCase());
      const raws = named.filter((x) => x.raw === sub);
      const of = raws.length === 0 || labelled.some((x) => x.raw !== sub) || (mpd && raws.some((x) => !labelled.includes(x))) ? labelled : [];
      if (of.length > 0) f.families = [...new Set(of.map((x) => x.fam))];
      f.sub_families = of.length > 0 ? [...new Set(of.map((x) => x.raw))] : [sub];
    }
    const q = text.trim();
    if (q !== "") f.text = q;
    return f;
  }, [line, family, subFamily, videoOff, text, subLabel, mpd]);
  const filter = useMemo<ReportFilter>(
    () => (severities.length === 0 ? base : { severities: [...severities], ...base }),
    [severities, base],
  );
  // Recherche plein texte active : l'arbre de structure signale que ses états l'ignorent (jusqu'au
  // démontage du rapport, qui perd sa recherche).
  const searching = base.text !== undefined;
  useEffect(() => {
    store.setState({ reportSearch: searching });
    return () => store.setState({ reportSearch: false });
  }, [store, searching]);

  const live = (e: Event): boolean => e.type === "report_counts" && e.session === session;
  const countsQ = useEngineQuery("report_counts", session === null ? null : { session, filter: base }, {
    refreshOn: live,
    attempt,
  });
  const groupsQ = useEngineQuery("report_groups", session === null || !grouped ? null : { session, filter }, {
    refreshOn: live,
    attempt,
  });
  const counts = valueOf(countsQ);
  const groupsValue = grouped ? valueOf(groupsQ) : null;
  const shown = severities.length === 0 ? SEVERITIES : severities;
  const total = counts === null ? 0 : shown.reduce((sum, s) => sum + counts[COUNT_OF[s]], 0);
  const runs = counts === null ? "" : counts.runs.join(",");
  // Vidéo prise par le moteur : il situe sur elle les messages sans vidéo (RPT.VIDEO.01).
  const taken = useApp((s) => s.videoTaken);

  // Messages de l'image courante (UI.SYNC.01 : le rapport suit l'image courante) : rang de décodage
  // par `frames_window`, puis `report_of_frame` ; leurs lignes sont marquées dans la liste.
  const root = useApp((s) => s.session?.file?.root ?? null);
  const several = useApp((s) => (s.session?.file?.videos.length ?? 0) > 1);
  const current = useApp((s) => s.current);
  const itemQ = useEngineQuery(
    "frames_window",
    session !== null && current !== null
      ? { session, video: current.video, mode: "all", pres_idx: current.presIdx, count: 1 }
      : null,
  );
  const item = valueOf(itemQ)?.items[0] ?? null;
  const ofFrameQ = useEngineQuery(
    "report_of_frame",
    session !== null && current !== null && item !== null && item.pres_idx === current.presIdx
      ? { session, video: current.video, decode_idx: item.decode_idx, limit: MAX_PAGE }
      : null,
    { refreshOn: live, version: String(taken) },
  );
  const ofFrame = ofFrameQ.status === "ready" ? ofFrameQ.value : null;
  const onFrame = useMemo(() => new Set(ofFrame?.rows.map((r) => r.seq) ?? []), [ofFrame]);

  // Groupes dépliés et ligne active : propres à la session et au filtre.
  const listOwner = JSON.stringify([session, filter, grouped]);
  const [expanded, setExpanded] = useState<{ owner: string; keys: ReadonlySet<string> }>({ owner: "", keys: new Set() });
  const expandedKeys = useMemo(
    () => (expanded.owner === listOwner ? expanded.keys : new Set<string>()),
    [expanded, listOwner],
  );
  const [activeState, setActiveState] = useState<{ owner: string; index: number } | null>(null);

  const all = useMemo<Segment>(() => ({ key: JSON.stringify(filter), filter, count: total }), [filter, total]);
  const groups = useMemo(() => groupsValue?.groups ?? [], [groupsValue]);
  const groupSegs = useMemo(
    () =>
      groups.map(
        (g): Segment => ({
          key: JSON.stringify([filter, g.id, g.pid]),
          filter: { ...filter, ids: [g.id], pids: [g.pid === null ? { type: "none" } : { type: "pid", pid: g.pid }] },
          count: g.stored,
        }),
      ),
    [groups, filter],
  );
  const layout = useMemo(() => (grouped ? layoutOf(groups, expandedKeys) : null), [grouped, groups, expandedKeys]);
  const count = layout === null ? total : layout.count;
  const itemAt = (i: number): Item => {
    if (layout === null) return { seg: all, row: i, kind: "row", group: null };
    const it = layout.at(i);
    const seg = groupSegs[it.group] ?? all;
    const group = groups[it.group] ?? null;
    return it.kind === "head"
      ? { seg, row: 0, kind: "head", group }
      : { seg, row: it.row, kind: "member", group };
  };

  // Fenêtre visible.
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const attachScroller = useCallback((el: HTMLDivElement | null) => {
    scrollerRef.current = el;
    setScroller(el);
  }, []);
  // Position de défilement propre à la liste (session, filtre, regroupement) : une autre liste
  // repart du début (son élément défilant est neuf, voir `key`).
  const [scroll, setScroll] = useState<{ owner: string; top: number }>({ owner: "", top: 0 });
  const scrollTop = scroll.owner === listOwner ? scroll.top : 0;
  const setScrollTop = (top: number): void => setScroll({ owner: listOwner, top });
  const keepActive = useRef<(vh: number) => void>(() => undefined);
  // Relue quand la densité posée sur <html> change (`--row-h`) : l'attribut, pas la préférence,
  // qui change avant que l'attribut soit posé.
  const density = useRootData("density");
  const rowH = useMemo(() => {
    void density;
    return rowHeightOf(scroller);
  }, [scroller, density]);
  const viewport = useViewport(scroller, (vh) => keepActive.current(vh));
  const active = activeState !== null && activeState.owner === listOwner && activeState.index < count ? activeState.index : null;
  // Détail mesuré de la ligne active : gardé quand elle sort de la vue, pour que la liste ne saute pas.
  const [detail, setDetail] = useState<{ owner: string; index: number; height: number } | null>(null);
  const detailHeight = detail !== null && detail.owner === listOwner && detail.index === active ? detail.height : 0;
  const win = windowFor(count, rowH, scrollTop, viewport, active === null || detailHeight === 0 ? null : { row: active, height: detailHeight });

  // Pages voulues : rangs visibles de chaque segment.
  const bySeg = new Map<string, WantedRows>();
  for (let i = win.first; i <= win.last; i++) {
    let seg: Segment;
    let row: number;
    if (layout === null) {
      seg = all;
      row = i;
    } else {
      const it = layout.at(i);
      const s = groupSegs[it.group];
      if (s === undefined || s.count === 0) continue;
      seg = s;
      row = it.kind === "head" ? 0 : it.row;
    }
    const w = bySeg.get(seg.key);
    if (w === undefined) bySeg.set(seg.key, { seg, first: row, last: row });
    else bySeg.set(seg.key, { seg, first: Math.min(w.first, row), last: Math.max(w.last, row) });
  }
  const rows = useReportRows(session, `${runs}|${taken}`, [...bySeg.values()]);

  const rowId = (i: number): string => `${baseId}-row-${i}`;
  // Vue redimensionnée : la ligne active y est ramenée (arrondi vers la ligne, jamais coupée).
  const keepActiveNow = (vh: number): void => {
    const el = scrollerRef.current;
    if (el === null || active === null) return;
    const raw = scrollTopFor(active, count, rowH, el.scrollTop, vh);
    if (raw === el.scrollTop) return;
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    el.scrollTop = st;
    setScrollTop(st);
  };
  useLayoutEffect(() => {
    keepActive.current = keepActiveNow;
  });

  /** Ligne `i` rendue visible et active. */
  const focusRow = (i: number): void => {
    if (count === 0) return;
    const to = Math.min(Math.max(0, i), count - 1);
    setActiveState({ owner: listOwner, index: to });
    const el = scrollerRef.current;
    if (el === null) return;
    // Arrondi vers la ligne : vers le bas quand la vue descend, vers le haut quand elle monte
    // (jamais une ligne active coupée par l'arrondi).
    const raw = scrollTopFor(to, count, rowH, el.scrollTop, viewport);
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    if (el.scrollTop !== st) el.scrollTop = st;
    setScrollTop(st);
  };

  const toggleGroup = (g: ReportGroup, open?: boolean): void => {
    if (!expandable(g)) return;
    const k = groupKey(g);
    const next = new Set(expandedKeys);
    if (open ?? !next.has(k)) next.add(k);
    else next.delete(k);
    setExpanded({ owner: listOwner, keys: next });
  };

  // Message demandé par une autre vue : sélectionné une fois la liste à jour (groupe déplié compris).
  const [pendingRow, setPendingRow] = useState<{ owner: string; index: number } | null>(null);
  useReveal({
    session,
    ready: countsQ.status === "ready" && (!grouped || groupsQ.status === "ready"),
    grouped,
    groups,
    groupSegs,
    all,
    expandedKeys,
    filtered: severities.length > 0 || Object.keys(base).length > 0,
    clearFilters: () => {
      store.setState({ reportLine: null });
      setSeverities([]);
      setFamily("");
      setSubFamily("");
      setVideoOff(new Set());
      setText("");
    },
    expand: (key) => setExpanded({ owner: listOwner, keys: new Set(expandedKeys).add(key) }),
    select: (index) => setPendingRow({ owner: listOwner, index }),
    fail: (e) => {
      if (session !== null) setNotice({ session, text: failureText(asFailure(e)).message });
    },
  });
  // Autre liste (filtre, session) : la sélection attendue n'a plus de sens.
  if (pendingRow !== null && pendingRow.owner !== listOwner) setPendingRow(null);
  // Liste rendue avec la ligne attendue (groupe déplié) : sélection, défilement et focus sur la
  // liste, après la mise en page (la hauteur défilable est celle de la nouvelle liste).
  useLayoutEffect(() => {
    if (pendingRow === null || pendingRow.owner !== listOwner || pendingRow.index >= count) return;
    const index = pendingRow.index;
    queueMicrotask(() => {
      setPendingRow(null);
      focusRow(index);
      scrollerRef.current?.closest<HTMLElement>('[role="treegrid"]')?.focus();
    });
  }, [pendingRow, listOwner, count]); // eslint-disable-line react-hooks/exhaustive-deps

  /** L'image du message `seq` devient l'image courante (réponse ignorée après une navigation plus récente). */
  const navigate = (seq: number): void => {
    if (session === null) return;
    const holds = beginNavigation(store);
    client.query("report_target", { session, seq }).then(
      (ref) => {
        if (!holds()) return;
        if (ref !== null && ref.pres_idx !== null) {
          setNotice(null);
          goToFrame(store.getState(), ref.pres_idx, ref.video);
        } else {
          setNotice({ session, text: t("nav-message-no-frame") });
        }
      },
      (e: unknown) => {
        if (!holds()) return;
        setNotice({ session, text: failureText(asFailure(e)).message });
      },
    );
  };
  const seqOf = (it: Item): number | null => {
    if (it.kind === "head") return it.group?.first_seq ?? null;
    return rows.row(it.seg, it.row)?.seq ?? null;
  };
  const openItem = (i: number): void => {
    const it = itemAt(i);
    // Message de manifeste (RPT.POS.01) : vue Manifeste à sa ligne, et son image s'il en a une.
    const r = it.kind === "head" ? undefined : rows.row(it.seg, it.row);
    if (r?.manifest !== undefined && ott !== null) {
      ott.openManifest(r.manifest);
      if (r.frame !== null) navigate(r.seq);
      return;
    }
    const seq = seqOf(it);
    if (seq !== null) navigate(seq);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (count === 0) return;
    const page = Math.max(1, Math.floor(viewport / rowH));
    const at = active ?? -1;
    switch (e.key) {
      case "ArrowDown":
        focusRow(at + 1);
        break;
      case "ArrowUp":
        focusRow(at <= 0 ? 0 : at - 1);
        break;
      case "PageDown":
        focusRow(at + page);
        break;
      case "PageUp":
        focusRow(at - page);
        break;
      case "Home":
        focusRow(0);
        break;
      case "End":
        focusRow(count - 1);
        break;
      case "ArrowRight":
      case "ArrowLeft": {
        if (active === null) return;
        const it = itemAt(active);
        if (it.group === null) return;
        if (it.kind === "head") toggleGroup(it.group, e.key === "ArrowRight");
        else if (e.key === "ArrowLeft") focusRow(active - it.row - 1);
        break;
      }
      case "Enter":
        if (active === null) return;
        openItem(active);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  // Piste de solution et chemin vers l'onglet Timing du message choisi (RPT.HINT.01, UI.TIMING.07).
  const chosen = active === null ? undefined : itemAt(active);
  const chosenRow = chosen === undefined || chosen.seg.count === 0 ? undefined : rows.row(chosen.seg, chosen.row);
  const detailed = chosenRow !== undefined && (chosenRow.hint != null || isTiming(chosenRow)) ? chosenRow : null;
  const [detailEl, setDetailEl] = useState<HTMLDivElement | null>(null);
  const detailSeq = detailed?.seq ?? null;
  useLayoutEffect(() => {
    if (detailEl === null || active === null) return undefined;
    // Hauteur du texte, qui dépend de la largeur ; sans mise en page (jsdom), celle d'une ligne.
    const measure = (): void => {
      if (!detailEl.isConnected) return;
      const height = detailEl.offsetHeight > 0 ? detailEl.offsetHeight : ROW_H;
      setDetail((d) => (d !== null && d.owner === listOwner && d.index === active && d.height === height ? d : { owner: listOwner, index: active, height }));
    };
    measure();
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    watch?.observe(detailEl);
    return () => watch?.disconnect();
  }, [detailEl, detailSeq, listOwner, active]);
  // Choisi au bas de la vue : le détail y entre aussi. Une fois par choix : la vue suit ensuite l'utilisateur.
  const shownSeq = useRef<number | null>(null);
  useLayoutEffect(() => {
    // Autre choix, sans détail (pas une ligne seulement hors des pages lues).
    if (active === null || (detailed === null && (chosenRow !== undefined || chosen?.seg.count === 0))) shownSeq.current = null;
    const el = scrollerRef.current;
    if (el === null || active === null || detailSeq === null || detailHeight === 0 || shownSeq.current === detailSeq) return;
    shownSeq.current = detailSeq;
    const to = scrollTopForDetail(active, count, rowH, el.scrollTop, viewport, detailHeight);
    if (to === el.scrollTop) return;
    el.scrollTop = to;
    setScrollTop(to);
  });
  const seeTiming = (row: ReportRow): void => {
    if (session === null) return;
    setNotice(null);
    const say = (placed: boolean): void => {
      if (!placed) setNotice({ session, text: t("report-timing-unplaced") });
    };
    seeInTiming(client, store, session, row).then(say).catch((e: unknown) => setNotice({ session, text: failureText(asFailure(e)).message }));
  };

  const canExport = session !== null;
  const openExport = (): void => {
    if (session !== null) setExporting({ session, filter, count: total, running });
  };
  useShortcuts([{ keys: EXPORT_SHORTCUT, run: openExport, enabled: () => canExport && !folded }]);

  const toggleSeverity = (s: Severity): void => {
    setSeverities((cur) => {
      const on = new Set(cur);
      if (on.has(s)) on.delete(s);
      else on.add(s);
      return SEVERITIES.filter((x) => on.has(x));
    });
  };

  // Ligne rendue.
  const subFamilies = new Set<string>();
  // MP4 à plusieurs vidéos : sans PID, deux « image 12 » se confondraient.
  const tracks = root?.type === "bmff" && several;
  const renderRow = (i: number, top: number): JSX.Element => {
    const it = itemAt(i);
    const r: ReportRow | undefined = it.seg.count > 0 ? rows.row(it.seg, it.row) : undefined;
    if (r !== undefined) subFamilies.add(subLabel(r.family, r.sub_family));
    const g = it.group;
    const severity = r?.severity ?? g?.severity ?? "info";
    const fam = r?.family ?? g?.family ?? null;
    const pres = r?.frame?.pres_idx ?? null;
    let description: string;
    if (r !== undefined) description = msg(r.description);
    else if (g !== null && g.stored === 0) description = t("report-group-muted", { id: g.id, count: n(g.total) });
    else description = t("report-row-loading");
    const open = g !== null && expandedKeys.has(groupKey(g));
    const canOpen = it.kind === "head" && g !== null && expandable(g);
    const classes = ["rp-row", `rp-${severity}`];
    if (i === active) classes.push("rp-active");
    const onCurrent = r !== undefined && onFrame.has(r.seq);
    if (onCurrent) classes.push("rp-current");
    if (it.kind === "member") classes.push("rp-member");
    if (it.kind === "head") classes.push("rp-head-row");
    return (
      // Infobulle au survol : description entière (la colonne la coupe) et navigation.
      <Tooltip key={i} content={t("report-row-hover-tip", { description, hint: t("report-row-tip") })}>
        <div
          // Clé portée par l’infobulle qui entoure la ligne.
          id={rowId(i)}
          role="row"
          aria-rowindex={i + 2}
          aria-level={it.kind === "member" ? 2 : 1}
          aria-expanded={canOpen ? open : undefined}
          aria-selected={i === active}
          aria-busy={r === undefined && !(g !== null && g.stored === 0) ? true : undefined}
          className={classes.join(" ")}
          style={{ top }}
          data-testid="report-row"
          data-kind={it.kind}
          data-seq={r?.seq}
          data-msg={r?.description.id}
          data-pres={pres ?? undefined}
          data-severity={severity}
          data-current={onCurrent ? true : undefined}
          onClick={() => setActiveState({ owner: listOwner, index: i })}
          onDoubleClick={() => openItem(i)}
        >
          <span role="gridcell" className="rp-c-type">
            {canOpen && (
              <Tooltip content={t(open ? "report-group-collapse-tip" : "report-group-expand-tip")}>
                <button
                  type="button"
                  tabIndex={-1}
                  className="rp-caret"
                  data-testid="report-group-toggle"
                  aria-label={t(open ? "report-group-collapse" : "report-group-expand")}
                  onClick={(e) => {
                    e.stopPropagation();
                    toggleGroup(g, !open);
                  }}
                  onDoubleClick={(e) => e.stopPropagation()}
                >
                  <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                    <path d={open ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
                  </svg>
                </button>
              </Tooltip>
            )}
            {it.kind === "head" && !canOpen && <span className="rp-caret-space" aria-hidden="true" />}
            <Led state={LED_OF[severity]} size={11} label={t(LED_LABEL_IDS[LED_OF[severity]])} />
            <span className="rp-type-label">{t(`report-type-${severity}`)}</span>
          </span>
          <span role="gridcell" className="rp-c-fam">
            {fam === null ? "" : t(`report-family-${fam}`)}
          </span>
          <span role="gridcell" className="rp-c-sub mono" translate="no">
            {r === undefined ? "" : subLabel(r.family, r.sub_family)}
          </span>
          <span role="gridcell" className="rp-c-num rp-c-img mono">
            {r === undefined ? "" : pres === null ? "—" : n(pres)}
            {tracks && r?.frame != null && ` · ${t("sheet-track", { n: r.frame.video })}`}
          </span>
          <span role="gridcell" className="rp-c-num rp-c-pos mono">
            {r === undefined ? "" : r.manifest !== undefined ? (
              <ManifestPosition
                pos={r.manifest}
                ott={ott}
                onOpen={(el) => {
                  setActiveState({ owner: listOwner, index: i });
                  el.closest<HTMLElement>('[role="treegrid"]')?.focus();
                  if (ott !== null && r.manifest !== undefined) ott.openManifest(r.manifest);
                }}
              />
            ) : r.box_pos !== undefined ? (
              <BoxPosition
                pos={r.box_pos}
                segment={r.segment ?? null}
                onOpen={(el) => {
                  setActiveState({ owner: listOwner, index: i });
                  el.closest<HTMLElement>('[role="treegrid"]')?.focus();
                  const pos = r.box_pos;
                  if (pos === undefined) return;
                  // Onglet Boîtes sur la boîte (Segments et son segment pour un segment), et son image s'il en a une.
                  store.getState().showBox(r.segment === undefined ? { type: "file" } : { type: "segment", index: r.segment }, pos.offset);
                  if (r.frame !== null) navigate(r.seq);
                }}
              />
            ) : r.offset === null ? "—" : n(r.offset)}
          </span>
          <span role="gridcell" className="rp-c-desc">
            {r?.arrival_source === "estimated" && (
              // Le contrôle de ce message lit l'heure d'arrivée, estimée d'après les PCR (RPT.ARRIVAL.01) :
              // marque rendue par le moteur, jamais déduite de l'indicateur.
              <Tooltip content={t("report-arrival-estimated-tip")}>
                <span
                  className="rp-estimated mono"
                  data-testid="report-arrival-estimated"
                  role="img"
                  aria-label={t("report-arrival-estimated-tip")}
                >
                  ≈
                </span>
              </Tooltip>
            )}
            {r?.segment !== undefined && ott !== null && ott.reconstructed.has(r.segment) && (
              // Message d'un segment reconstitué (HLS.RECON.07) : marque d'origine, jamais une couleur d'état.
              <Tooltip content={t("report-reconstructed-tip")}>
                <span className="rp-recon mono" role="img" aria-label={t("report-reconstructed")} data-testid="report-recon">
                  R
                </span>
              </Tooltip>
            )}
            <span className="rp-desc-text" data-testid="report-description">
              {description}
            </span>
            {it.kind === "head" && g !== null && g.total > 1 && (
              <span className="rp-badge mono" data-testid="report-group-count">
                {t("report-group-count", { count: n(g.total) })}
              </span>
            )}
          </span>
        </div>
      </Tooltip>
    );
  };

  const renderDetail = (r: ReportRow, top: number): JSX.Element => (
    <div key="detail" ref={setDetailEl} role="row" className="rp-detail" style={{ top }} data-testid="report-detail">
      <span role="gridcell" className="rp-detail-text">
        {r.hint != null && (
          <>
            <span className="rp-detail-label">{t("timing-hint")}</span> {t(r.hint)}
          </>
        )}
      </span>
      {isTiming(r) && (
        <span role="gridcell">
          <Tooltip content={t("report-see-timing-tip")}>
            <button
              type="button"
              className="rp-button"
              data-testid="report-see-timing"
              onClick={() => seeTiming(r)}
              // Entrée et Espace sont au bouton, pas à la ligne active.
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") e.stopPropagation();
              }}
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M3 17l5-6 4 4 6-8 3 3" />
              </svg>
              {t("report-see-timing")}
            </button>
          </Tooltip>
        </span>
      )}
    </div>
  );

  // Corps : jamais « aucun message » tant que la lecture est en cours ou en échec.
  let body: JSX.Element;
  const countsError = countsQ.status === "error" ? countsQ.error : null;
  const groupsError = grouped && groupsQ.status === "error" ? groupsQ.error : null;
  const retry = (): void => setAttempt((a) => a + 1);
  if (session === null) {
    body = <EmptyState led="off" title={t("report-no-file")} body={t("report-no-file-body")} />;
  } else if (counts === null) {
    body = countsError !== null ? <ViewError error={countsError} onRetry={retry} /> : <LoadingState />;
  } else if (grouped && groupsValue === null) {
    body = groupsError !== null ? <ViewError error={groupsError} onRetry={retry} /> : <LoadingState />;
  } else if (total === 0) {
    const filtered = severities.length > 0 || Object.keys(base).length > 0;
    // Occurrences toutes en sourdine (une ligne de manifeste d'un long direct, par exemple) : jamais
    // « aucun message ». Le moteur les compte sans leur gravité : sous un filtre de gravité, elles ne
    // sont dites qu'en complément.
    const mutedOnly = counts.muted;
    const none = mutedOnly === 0 && !filtered && !running;
    const [title, text2, led]: [string, string, LedState] =
      base.sub_families?.[0] === ""
        ? [t("report-empty-no-subfamily"), t("report-empty-no-subfamily-body"), "info"]
        : mutedOnly > 0 && severities.length > 0
        ? [t("report-empty-filtered"), t("report-empty-filtered-muted-body", { n: mutedOnly, count: n(mutedOnly) }), "info"]
        : mutedOnly > 0
        ? [t("report-empty-muted", { n: mutedOnly, count: n(mutedOnly) }), t("report-empty-muted-body"), "warn"]
        : filtered
          ? [t("report-empty-filtered"), t("report-empty-filtered-body"), "info"]
          : running
            ? [t("report-empty-running"), t("report-empty-running-body"), "run"]
            : [t("report-empty"), t("report-empty-body"), "ok"];
    body = (
      <div className="rp-empty" data-testid="report-empty">
        {none ? <NoMessage /> : <EmptyState led={led} title={title} body={text2} live="status" />}
      </div>
    );
  } else {
    const visible: JSX.Element[] = [];
    for (let i = win.first; i <= win.last; i++) {
      const top = win.top + (i - win.first) * rowH;
      visible.push(renderRow(i, top + (active !== null && i > active ? detailHeight : 0)));
      if (i === active && detailed !== null) visible.push(renderDetail(detailed, top + rowH));
    }
    body = (
      <Tooltip content={t("report-row-tip")} hover={false}>
        <div
          role="treegrid"
          tabIndex={0}
          aria-label={t("report-table")}
          aria-rowcount={count + 1}
          aria-activedescendant={active !== null && active >= win.first && active <= win.last ? rowId(active) : undefined}
          className="rp-grid"
          data-testid="report-table"
          onKeyDown={onKeyDown}
        >
          <div role="rowgroup" className="rp-colheads">
            <div role="row" aria-rowindex={1} className="rp-colhead-row">
              <Tooltip content={t("report-col-type-tip")}>
                <span role="columnheader" className="rp-c-type">{t("report-col-type")}</span>
              </Tooltip>
              <Tooltip content={t("report-col-family-tip")}>
                <span role="columnheader" className="rp-c-fam">{t("report-col-family")}</span>
              </Tooltip>
              <Tooltip content={t("report-col-sub-tip")}>
                <span role="columnheader" className="rp-c-sub">{t("report-col-sub")}</span>
              </Tooltip>
              <Tooltip content={t("report-col-frame-tip")}>
                <span role="columnheader" className="rp-c-num rp-c-img">{t("report-col-frame")}</span>
              </Tooltip>
              <Tooltip content={t("report-col-offset-tip")}>
                <span role="columnheader" className="rp-c-num rp-c-pos">{t("report-col-offset")}</span>
              </Tooltip>
              <Tooltip content={t("report-col-description-tip")}>
                <span role="columnheader" className="rp-c-desc">{t("report-col-description")}</span>
              </Tooltip>
            </div>
          </div>
          <div
            key={listOwner}
            ref={attachScroller}
            className="rp-scroller"
            data-testid="report-scroller"
            onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          >
            <div role="rowgroup" className="rp-sizer" style={{ height: win.height + detailHeight }}>
              {visible}
            </div>
          </div>
        </div>
      </Tooltip>
    );
  }

  // Bandeau des échecs qui laissent la liste affichée (compteurs relus, pages, groupes).
  const pageError = total > 0 ? rows.error : null;
  const staleError = counts !== null ? countsError ?? (groupsValue !== null ? groupsError : null) : null;
  const alertError = pageError ?? staleError;

  const muted = counts?.muted ?? 0;
  const parts: string[] = [];
  if (counts !== null) {
    parts.push(t("report-total", { n: total, count: n(total) }));
    if (groupsValue !== null) parts.push(t("report-groups", { n: groups.length, count: n(groups.length) }));
    if (muted > 0) parts.push(t("report-muted", { count: n(muted) }));
  }
  if (session !== null && running) parts.push(t("report-running"));
  const mine = notice !== null && notice.session === session ? notice.text : null;

  return (
    <div className={["rp", ...(mpd ? ["rp-dash"] : []), ...(tracks ? ["rp-tracks"] : [])].join(" ")} tabIndex={-1} data-check-focus data-testid="report-view" data-running={session !== null && running}>
      <div className="rp-head">
        <span className="rp-title">{t("report-title")}</span>
        <div ref={chipsRef} role="group" aria-label={t("report-quick")} className="rp-chips">
          {SEVERITIES.map((s) => {
            const on = severities.includes(s);
            return (
              <Tooltip key={s} content={t(`report-chip-${s}-tip`)}>
                <button
                  type="button"
                  className="rp-chip"
                  aria-pressed={on}
                  data-testid={`report-chip-${s}`}
                  disabled={session === null}
                  onClick={() => toggleSeverity(s)}
                >
                  <Led state={LED_OF[s]} size={11} label={t(LED_LABEL_IDS[LED_OF[s]])} />
                  <span className="mono rp-chip-n">{counts === null ? "—" : n(counts[COUNT_OF[s]])}</span>
                  <span>{t(`report-chip-${s}`)}</span>
                </button>
              </Tooltip>
            );
          })}
        </div>
        {line !== null && <LinePill pos={line} ott={ott} onRemove={removeLine} />}
        <label className="rp-field">
          <span>{t("report-family")}</span>
          <Tooltip content={t("report-family-tip")}>
            <select
              data-testid="report-family"
              value={family}
              onChange={(e) => setFamily(e.currentTarget.value as FamilyName | "")}
            >
              <option value="">{t("report-all")}</option>
              {FAMILIES.map((f) => (
                <option key={f} value={f}>
                  {t(`report-family-${f}`)}
                </option>
              ))}
            </select>
          </Tooltip>
        </label>
        {family === "video" ? (
          <SubfamilyFilter session={session} filter={filter} version={runs} reading={countsQ.status === "loading"} off={videoOff} onChange={setVideoOff} />
        ) : (
          <label className="rp-field">
            <span>{t("report-subfamily")}</span>
            <Tooltip content={t("report-subfamily-tip")}>
              <input
                className="rp-sub-input mono"
                data-testid="report-subfamily"
                list={`${baseId}-subs`}
                placeholder={t("report-all")}
                value={subFamily}
                spellCheck={false}
                onChange={(e) => setSubFamily(e.currentTarget.value)}
              />
            </Tooltip>
          </label>
        )}
        <label className="rp-search">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
            <path d="M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4-4" />
          </svg>
          <Tooltip content={t("report-search-tip")}>
            <input
              type="search"
              data-testid="report-search"
              placeholder={t("report-search")}
              aria-label={t("report-search")}
              value={text}
              onChange={(e) => setText(e.currentTarget.value)}
            />
          </Tooltip>
        </label>
        <label className="rp-check">
          <Tooltip content={t("report-group-tip")}>
            <input
              type="checkbox"
              data-testid="report-group"
              checked={grouped}
              onChange={(e) => setGrouped(e.currentTarget.checked)}
            />
          </Tooltip>
          {t("report-group")}
        </label>
        <div className="rp-spacer" />
        {mine !== null && (
          <span className="rp-notice" role="status" data-testid="report-notice">
            {mine}
          </span>
        )}
        {groupsValue?.truncated === true && (
          <Tooltip content={t("report-groups-truncated-tip")}>
            <span className="rp-cut" tabIndex={0} data-testid="report-groups-truncated">
              <Led state="warn" size={11} label={t(LED_LABEL_IDS.warn)} />
              {t("report-groups-truncated", { count: n(groups.length) })}
            </span>
          </Tooltip>
        )}
        <span className="rp-total mono" data-testid="report-total">
          {parts.join(" · ")}
        </span>
        <Tooltip content={t("report-export-tip")} shortcut={EXPORT_SHORTCUT}>
          <button
            type="button"
            className="rp-button"
            data-testid="report-export"
            aria-disabled={!canExport}
            onClick={openExport}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M12 4v11M7 10l5 5 5-5M5 20h14" />
            </svg>
            {t("report-export")}
          </button>
        </Tooltip>
        {onHide !== undefined && (
          <Tooltip content={t("report-collapse-tip")} shortcut={PANEL_SHORTCUTS.report}>
            <button type="button" className="rp-icon-button" aria-label={t("report-collapse")} onClick={onHide}>
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M6 9l6 6 6-6" />
              </svg>
            </button>
          </Tooltip>
        )}
      </div>
      {alertError !== null && (
        <div className="rp-alert" role="alert" data-testid="report-alert">
          <Led state="err" size={11} label={t(LED_LABEL_IDS.err)} />
          <span>{t("report-read-failed", { reason: failureText(alertError).message })}</span>
          <Tooltip content={t("view-retry-tip")}>
            <button
              type="button"
              className="rp-button"
              onClick={() => {
                rows.retry();
                retry();
              }}
            >
              {t("action-retry")}
            </button>
          </Tooltip>
        </div>
      )}
      {session !== null && <CheckNotice />}
      <datalist id={`${baseId}-subs`}>
        {[...subFamilies].sort().map((s) => (
          <option key={s} value={s} />
        ))}
      </datalist>
      {body}
      {exporting !== null && (
        <ExportDialog
          session={exporting.session}
          source={
            exporting.session === session
              ? { kind: "report", filter, count: total }
              : { kind: "report", filter: exporting.filter, count: exporting.count }
          }
          running={exporting.session === session ? running : exporting.running}
          onClose={() => setExporting(null)}
        />
      )}
    </div>
  );
}

/**
 * Pastille du filtre par ligne de manifeste : « ligne 37 de 1080p » (jamais d'identifiant d'URL), un
 * seul arrêt de tabulation ; clic, Entrée, Espace, Suppr ou Retour arrière la retirent.
 */
function LinePill({
  pos,
  ott,
  onRemove,
}: {
  pos: ManifestPos;
  ott: ReportOtt | null;
  onRemove: (pill: HTMLElement) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const label = t("report-line-filter", {
    line: formatInt(pos.line, l),
    playlist: playlistName(pos.playlist, ott?.manifest ?? null, t, l),
  });
  return (
    <Tooltip content={t("report-line-filter-tip")}>
      <button
        type="button"
        className="rp-line"
        data-testid="report-line-filter"
        aria-label={t("report-line-filter-remove", { filter: label })}
        onClick={(e) => onRemove(e.currentTarget)}
        onKeyDown={(e) => {
          if (e.key !== "Delete" && e.key !== "Backspace") return;
          e.preventDefault();
          onRemove(e.currentTarget);
        }}
      >
        <span className="rp-line-label">{label}</span>
        <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
          <path d="M6 6l12 12M18 6L6 18" />
        </svg>
      </button>
    </Tooltip>
  );
}

/**
 * Position d'un message MP4 (MP4.CHECK.01) : « moov/trak[1]/…/stsz @ 0x6AC7621D » (chemin abrégé,
 * entier en infobulle) ou « seg. 391 + 0x9C » dans un segment ; lien vers la boîte (pas un arrêt
 * de tabulation).
 */
function BoxPosition({ pos, segment, onOpen }: { pos: BoxPosView; segment: number | null; onOpen: (el: HTMLElement) => void }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const offset = formatHex(pos.offset, 1, upper);
  // Numéro montré : celui de la table des segments (séquence ; fragment d'un fMP4 local), rendu
  // par le moteur (`unit`) ; à défaut, le rang compté à partir de 1.
  const unit = segment === null ? null : (pos.unit ?? { kind: "segment" as const, number: segment + 1 });
  const number = unit === null ? "" : formatInt(unit.number, l);
  const period = pos.unit?.period == null ? "" : `Period[${pos.unit.period}] · `;
  const label =
    unit === null ? t("report-pos-box", { path: shortBoxPath(pos.path), offset }) : `${period}${t(`report-pos-box-${unit.kind}`, { number, offset })}`;
  const tip =
    unit === null ? t("report-pos-box-tip", { path: pos.path, offset }) : `${period}${t(`report-pos-box-${unit.kind}-tip`, { path: pos.path, number, offset })}`;
  return (
    <Tooltip content={tip}>
      <button
        type="button"
        tabIndex={-1}
        className="rp-pos-link"
        data-testid="report-pos-box"
        data-path={pos.path}
        onClick={(e) => {
          e.stopPropagation();
          onOpen(e.currentTarget);
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        {label}
      </button>
    </Tooltip>
  );
}

/** Chemin d'un élément du MPD : coupé avant son dernier élément, celui que le message vise. */
function PathText({ path }: { path: string }): JSX.Element {
  const cut = path.lastIndexOf("/") + 1;
  return (
    <span className="rp-path" translate="no">
      <span className="rp-path-head">{path.slice(0, cut)}</span>
      <span className="rp-path-tail">{path.slice(cut)}</span>
    </span>
  );
}

/**
 * Position d'un message d'un MPD : le chemin de l'élément, sa ligne en infobulle (RPT.POS.02) ; d'un
 * message d'une playlist : « 1080p · ligne 37 », lien vers la vue Manifeste (pas un arrêt
 * de tabulation : Entrée sur le message fait de même).
 */
function ManifestPosition({
  pos,
  ott,
  onOpen,
}: {
  pos: ManifestPos;
  ott: ReportOtt | null;
  /** Lien actionné (`el` : le lien, dans la ligne du rapport). */
  onOpen: (el: HTMLElement) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const line = formatInt(pos.line, l);
  const path = pos.path ?? null;
  const playlist = playlistName(pos.playlist, ott?.manifest ?? null, t, l);
  const label = path === null ? t("report-pos-manifest", { playlist, line }) : <PathText path={path} />;
  if (ott === null) return <span data-testid="report-pos-manifest">{label}</span>;
  return (
    <Tooltip content={path === null ? t("report-pos-manifest-tip") : t("report-pos-dash", { path, line })}>
      <button
        type="button"
        tabIndex={-1}
        className="rp-pos-link"
        data-testid="report-pos-manifest"
        onClick={(e) => {
          e.stopPropagation();
          onOpen(e.currentTarget);
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        {label}
      </button>
    </Tooltip>
  );
}
