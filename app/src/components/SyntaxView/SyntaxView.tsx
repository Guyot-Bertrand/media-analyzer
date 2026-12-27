// Onglet Syntaxe (SyntaxView.dc.html, FicheB) : la fiche en clair de la vidéo en vue principale
// (`VideoSheet`, UI.SHEET.01) ; à droite, la vue brute : jeux de paramètres en vigueur pour l'image courante
// (section repliable), puis unités de son access unit dans l'ordre du flux (SYN.TREE.01), colonnes
// élément, valeur, longueur et offset en bits depuis le début de l'unité, interprétation
// (SYN.TREE.02) ; bascule décimal / hexadécimal des valeurs (SYN.VIEW.01) ; dessous, vue
// hexadécimale synchronisée (SYN.VIEW.03, `HexView`). Les deux vues s'ouvrent et se ferment, leur état est
// retenu ; la recherche par nom, qui met en évidence et déplie les parents, tout déplier, tout replier
// (SYN.VIEW.02) et la faute suivante ouvrent la vue brute. « Champ » d'une ligne de la fiche y sélectionne
// le champ, « Message » sélectionne le message dans le rapport (UI.SHEET.02). Éléments en faute en couleur
// de leur gravité, règle(s) violée(s) en infobulle (SYN.ERR.01), Ctrl+Entrée mène à leur message ; noms
// normatifs jamais traduits, infobulles traduites (I18N.TERMS.01). Les arbres viennent de `syntax_frame`
// (et `syntax_bytes`) : unités non détaillées (`omitted`), arbres bornés (feuilles `not_detailed_data`),
// place inconnue des unités d'un jeu (`offset_known`) sont dits, jamais devinés. Une image illisible ou pas
// indexée ne vide que la vue brute, jamais la fiche.
import { useFrameItem } from "../../hooks/useFrameItem";
import { NotIndexedState } from "../EmptyState/NotIndexedState";
import { useSessionAction } from "../../hooks/useSessionAction";
import { MAX_DETAILED_UNITS, type ActiveParamView, type FieldTarget, type ParamValue, type SyntaxFrame } from "@contract";
import { useEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { useLow } from "../../hooks/useLow";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { asFailure } from "../../api/errors";
import { useApp, useAppStore, useClient } from "../../store/context";
import { beginNavigation, goToFrame } from "../../store/goto";
import { firstNodeStartingIn } from "../../syntax/bits";
import { EmptyState, LoadingState, ViewError, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { HexView, type HexUnit } from "../HexView/HexView";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { CheckStatus, syntaxJob } from "./CheckStatus";
import { revealFault, revealSeq } from "../ReportTable/reveal";
import { Tooltip, focusQuietly } from "../Tooltip/Tooltip";
import { CheckActions, useCheck, useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";
import { VideoSheet } from "../VideoSheet/VideoSheet";
import {
  ancestorKeys,
  faultNodes,
  flatten,
  isOpenIn,
  opened,
  rowKey,
  searchNodes,
  toggled,
  unitsOf,
  type Expansion,
  type NodeRef,
  type PaneId,
  type SyntaxRow,
  type UnitEntry,
} from "./rows";
import { rowViewer, setLabel } from "./rowView";
import { SyntaxColumns, SyntaxPane } from "./SyntaxPane";
import { findField } from "./target";
import { useSyntaxBytes } from "./useSyntaxBytes";
import "./SyntaxView.css";

/** Raccourcis de la vue (maquette). */
export const SYNTAX_SHORTCUTS = {
  base: "Ctrl+H",
  search: "Ctrl+F",
  next: "F3",
  expand: "Ctrl+Shift++",
  collapse: "Ctrl+Shift+-",
  /** Autre notation du même raccourci (claviers où le tiret demande Maj). */
  collapseAlt: "Ctrl+Shift+_",
  hex: "Ctrl+Shift+H",
  raw: "Ctrl+B",
} as const;

/** Ce qu'un lien n'a pas pu montrer : la cause, dite avec l'état du moment et dans la langue du moment. */
type LinkNote =
  | { kind: "message-gone" }
  | { kind: "message-none" }
  /** Pas de message, et le contrôle n'est pas fini (ou son état n'est pas connu). */
  | { kind: "unchecked" }
  | { kind: "field-missing"; field: string; pres: number }
  | { kind: "failure"; failure: Failure };

/** Image dont parle une note : elle s'en va avec elle. */
const noteOwner = (session: number | null, current: { video: number; presIdx: number } | null): string => `${session}:${current?.video}:${current?.presIdx}`;

/** Valeur d'un paramètre de message, en nombre (identifiant d'image, piste). */
function paramNumber(params: [string, ParamValue][], key: string): number | null {
  const v = params.find(([k]) => k === key)?.[1];
  return v !== undefined && v.type !== "text" ? v.value : null;
}


export function SyntaxView({ compact = false }: { compact?: boolean }): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const failureText = useFailureText();
  const client = useClient();
  const store = useAppStore();
  const checkText = useCheckText();
  const sheet = useSheetState();

  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const current = useApp((s) => s.current);
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const lifecycle = useApp((s) => s.lifecycle);
  const jobs = useApp((s) => s.jobs);
  const session = ready ? sessionId : null;
  const video = current?.video ?? null;
  const presIdx = current?.presIdx ?? null;
  // Codec de la piste, rendu par le moteur (`VideoInfo.codec`).
  const videos = useApp((s) => s.session?.file?.videos ?? null);
  const codec = videos?.find((v) => v.video === video)?.codec ?? null;

  const [attempt, setAttempt] = useState(0);
  const base = session !== null && video !== null ? { session, video } : null;
  // Image courante (règle commune `useFrameItem`) : absente, pas encore indexée ou jamais.
  const { item, query: itemQ, missing } = useFrameItem(base, presIdx, attempt);
  const notIndexed = missing !== null;
  const frameQ = useEngineQuery("syntax_frame", base !== null && item !== null ? { ...base, decode_idx: item.decode_idx } : null, {
    attempt,
  });
  const itemError = itemQ.status === "error" ? itemQ.error : null;
  const frameError = frameQ.status === "error" ? frameQ.error : null;
  const failed = itemError ?? frameError;
  // Syntaxe lue pour la demande en cours ; une syntaxe d'une autre piste n'est jamais montrée.
  const fresh: SyntaxFrame | null = frameQ.status === "ready" && frameQ.value.video === video ? frameQ.value : null;
  // Pas d'à-coup au pas à pas : les arbres de l'image précédente (même session, même piste) restent
  // affichés, marqués en cours, tant que la suivante se lit (état ajusté pendant le rendu). Jamais
  // quand la lecture a échoué ou que l'image courante n'est pas indexée : ce n'est pas elle.
  const [shown, setShown] = useState<{ session: number; frame: SyntaxFrame } | null>(null);
  if (fresh !== null && session !== null && (shown === null || shown.frame !== fresh || shown.session !== session)) {
    setShown({ session, frame: fresh });
  }
  const previous = shown !== null && shown.session === session && shown.frame.video === video && current !== null ? shown.frame : null;
  const frame: SyntaxFrame | null = failed !== null || notIndexed ? null : (fresh ?? previous);
  const frameKey = frame === null || session === null ? "" : `${session}:${frame.video}:${frame.decode_idx}`;
  const units = useMemo(() => (frame === null ? { params: [], au: [] } : unitsOf(frame)), [frame]);
  const allUnits = useMemo(() => [...units.params, ...units.au], [units]);

  // Base, recherche, dépliage, sélection, vue hexadécimale.
  // Base à l'ouverture de la vue et à chaque changement du réglage (SET.DISPLAY.01) ; la bascule
  // de la vue (Ctrl+H) vaut jusque-là.
  const syntaxHex = useApp((s) => s.prefs.syntaxHex);
  const [hex, setHex] = useState(syntaxHex);
  const [hexSetting, setHexSetting] = useState(syntaxHex);
  if (hexSetting !== syntaxHex) {
    setHexSetting(syntaxHex);
    setHex(syntaxHex);
  }
  // Octets : choix de l'utilisateur, sinon repliés dans une fenêtre basse jusqu'à ce qu'un champ soit demandé.
  const hexChosen = useApp((s) => s.prefs.syntaxHexPanel);
  const low = useLow();
  const [fieldAsked, setFieldAsked] = useState(false);
  const showHex = hexChosen ?? (!low || fieldAsked);
  const showRaw = useApp((s) => s.prefs.syntaxRaw);
  const toggleHex = (): void => store.getState().updatePrefs({ syntaxHexPanel: !showHex });
  const rawRef = useRef<HTMLElement>(null);
  const rawToggle = useRef<HTMLButtonElement>(null);
  const toggleRaw = (): void => {
    // Vue brute refermée avec le focus : il passe à sa bascule.
    if (rawRef.current?.contains(document.activeElement) === true && rawToggle.current !== null) focusQuietly(rawToggle.current);
    store.getState().updatePrefs({ syntaxRaw: !store.getState().prefs.syntaxRaw });
  };
  const openRaw = (): void => {
    if (!store.getState().prefs.syntaxRaw) store.getState().updatePrefs({ syntaxRaw: true });
  };
  const [paramsFolded, setParamsFolded] = useState(false);
  const [query, setQuery] = useState("");
  const [matchAt, setMatchAt] = useState(0);
  const [expansion, setExpansion] = useState<{ owner: number | null; e: Expansion }>({
    owner: null,
    e: { all: false, flipped: new Set() },
  });
  const exp: Expansion = expansion.owner === session ? expansion.e : { all: false, flipped: new Set() };
  const setExp = (e: Expansion): void => setExpansion({ owner: session, e });
  const [selection, setSelection] = useState<{ owner: string; key: string; pane: PaneId } | null>(null);
  const [active, setActive] = useState<{ owner: string; params: string | null; au: string | null }>({
    owner: "",
    params: null,
    au: null,
  });
  const activeOf = (pane: PaneId): string | null => (active.owner === frameKey ? active[pane] : null);
  const selected = selection !== null && selection.owner === frameKey ? selection : null;
  const searchRef = useRef<HTMLInputElement>(null);

  const isOpen = isOpenIn(exp);
  const paramRows = useMemo(() => flatten(units.params, isOpen), [units, exp]); // eslint-disable-line react-hooks/exhaustive-deps
  const auRows = useMemo(() => flatten(units.au, isOpen), [units, exp]); // eslint-disable-line react-hooks/exhaustive-deps
  const matches = useMemo(() => searchNodes(allUnits, query), [allUnits, query]);
  const matchKeys = useMemo(() => new Set(matches.map((m) => rowKey(m.unit, m.node))), [matches]);
  const faults = useMemo(() => faultNodes(allUnits), [allUnits]);

  /** Nœud amené en vue : parents dépliés, ligne active de son volet et sélectionnée. */
  const reveal = (ref: NodeRef, e: Expansion = exp): void => {
    const key = rowKey(ref.unit, ref.node);
    if (ref.unit.pane === "params") setParamsFolded(false);
    setExp(opened(e, ancestorKeys(ref.unit, ref.node)));
    setSelection({ owner: frameKey, key, pane: ref.unit.pane });
    setActive((a) => ({ ...(a.owner === frameKey ? a : { params: null, au: null }), owner: frameKey, [ref.unit.pane]: key }));
  };

  /** Ancêtres de toutes les correspondances ouverts. */
  const withMatchesOpen = (e: Expansion, found: readonly NodeRef[]): Expansion =>
    opened(e, found.flatMap((m) => ancestorKeys(m.unit, m.node)));

  const onSearch = (q: string): void => {
    setQuery(q);
    setMatchAt(0);
    const found = searchNodes(allUnits, q);
    const first = found[0];
    if (first === undefined) return;
    openRaw();
    reveal(first, withMatchesOpen(exp, found));
  };
  const stepMatch = (d: number): void => {
    if (matches.length === 0) return;
    const i = (((matchAt + d) % matches.length) + matches.length) % matches.length;
    setMatchAt(i);
    const m = matches[i];
    if (m === undefined) return;
    openRaw();
    reveal(m);
  };
  // Autre image avec une recherche en cours : ses correspondances sont dépliées à leur tour (état
  // ajusté pendant le rendu, à l'arrivée de l'image).
  const [seenFrame, setSeenFrame] = useState("");
  if (seenFrame !== frameKey) {
    setSeenFrame(frameKey);
    // Correspondances d'une autre image : le compteur et la sélection repartent de la première.
    setMatchAt(0);
    const first = matches[0];
    if (frameKey !== "" && first !== undefined) reveal(first, withMatchesOpen(exp, matches));
  }

  const nextFault = (): void => {
    if (faults.length === 0) return;
    const order = allUnits.map((u) => u.key);
    const sel = selected === null ? null : selected.key;
    const pos = (r: NodeRef): [number, number] => [order.indexOf(r.unit.key), r.node];
    let target = faults[0];
    if (sel !== null) {
      const [uk, nk] = sel.split(":");
      const cur: [number, number] = [order.indexOf(uk ?? ""), nk === undefined ? -1 : Number(nk)];
      target = faults.find((f) => {
        const [a, b] = pos(f);
        return a > cur[0] || (a === cur[0] && b > cur[1]);
      }) ?? faults[0];
    }
    if (target === undefined) return;
    openRaw();
    reveal(target);
  };
  const expandAll = (all: boolean): void => {
    openRaw();
    setExp({ all, flipped: new Set() });
  };

  // Ce qu'un lien de la fiche ou de la vue brute n'a pas pu montrer, et pourquoi.
  const [note, setNote] = useState<{ owner: string; cause: LinkNote } | null>(null);
  const now = useCheck();
  /** État du contrôle à l'arrivée d'une réponse, pas à sa demande. */
  const latestNow = useRef(now);
  useEffect(() => {
    latestNow.current = now;
  });
  // Le contrôle s'est fini depuis : le lien peut avoir une autre réponse.
  const over = note?.cause.kind === "unchecked" && now?.check.pass.type === "done";
  const said = note !== null && !over && note.owner === noteOwner(session, current) ? note.cause : null;
  if (note !== null && said === null) setNote(null);
  /** Image courante au moment de l'appel, qui peut suivre une navigation. */
  const say = (cause: LinkNote): void => {
    const s = store.getState();
    if (session !== null && s.sessionId === session) setNote({ owner: noteOwner(session, s.current), cause });
  };
  const sayText = (cause: LinkNote): string => {
    switch (cause.kind) {
      case "message-gone":
        return t("syntax-message-gone");
      case "message-none":
        return t("syntax-message-none");
      case "unchecked":
        return [t("syntax-message-unchecked"), ...(now === null ? [] : [checkText(now.check, now.indexEnded).text])].join(" ");
      case "field-missing":
        return t("syntax-field-missing", { field: cause.field, frame: n(cause.pres) });
      case "failure":
        return failureText(cause.failure).message;
    }
  };

  // Champ demandé par la fiche. Son jeu est en vigueur pour l'image courante : sélectionné sur place, sans
  // la changer. Sinon, l'image d'où il vient devient l'image courante, puis il y est cherché.
  const target = useApp((s) => s.syntaxTarget);
  const [asked, setAsked] = useState<{ nonce: number; done: boolean }>({ nonce: -1, done: true });
  const [focusRow, setFocusRow] = useState<{ nonce: number; pane: PaneId } | null>(null);
  if (target !== null && target.nonce !== asked.nonce) {
    setAsked({ nonce: target.nonce, done: false });
    setNote(null);
  }
  const wanted = target !== null && target.nonce === asked.nonce && !asked.done && target.video === video ? target : null;
  // Syntaxe de l'image courante elle-même, jamais celle de la précédente.
  const here = fresh !== null && fresh.pres_idx === presIdx && failed === null && !notIndexed ? fresh : null;
  const found = wanted === null || here === null ? null : findField(units, wanted, here.decode_idx === wanted.decodeIdx);
  if (wanted !== null && found !== null) {
    setAsked({ nonce: wanted.nonce, done: true });
    setFocusRow({ nonce: wanted.nonce, pane: found.unit.pane });
    setFieldAsked(true);
    reveal(found);
  } else if (wanted !== null && here !== null && here.decode_idx === wanted.decodeIdx) {
    setAsked({ nonce: wanted.nonce, done: true });
    setNote({ owner: noteOwner(session, current), cause: { kind: "field-missing", field: wanted.field, pres: here.pres_idx } });
  }
  /** Image où le champ demandé doit être cherché, quand ce n'est pas la courante. */
  const away = wanted !== null && found === null && (here !== null ? here.decode_idx !== wanted.decodeIdx : failed !== null || notIndexed) ? wanted : null;
  const went = useRef(-1);
  useEffect(() => {
    if (away === null || session === null) return;
    const drop = (): void => {
      setAsked((a) => (a.nonce === away.nonce ? { ...a, done: true } : a));
      if (failed !== null) say({ kind: "failure", failure: failed });
    };
    // Arrivé ailleurs que demandé (autre navigation, image illisible) : la demande est abandonnée.
    if (went.current === away.nonce) {
      drop();
      return;
    }
    went.current = away.nonce;
    const mine = beginNavigation(store);
    // Demande retirée entre-temps (vue fermée, autre vidéo) : l'image ne bouge plus.
    const holds = (): boolean => mine() && store.getState().syntaxTarget?.nonce === away.nonce;
    client.query("frame_data", { session, video: away.video, decode_idx: away.decodeIdx }).then(
      (d) => {
        const at = store.getState().current;
        // Abandonnée aussi si l'image courante est déjà celle-là : c'est elle qui ne se lit pas.
        if (!holds() || (at?.video === d.video && at.presIdx === d.entry.pres_idx)) drop();
        else goToFrame(store.getState(), d.entry.pres_idx, d.video);
      },
      (e: unknown) => {
        drop();
        if (holds()) say({ kind: "failure", failure: asFailure(e) });
      },
    );
  }, [away, session, client, store]); // eslint-disable-line react-hooks/exhaustive-deps -- `failed` et `say` : ceux du moment où la demande change
  // Demande réglée : retirée, et le clavier passe à la ligne montrée.
  useEffect(() => {
    if (asked.done && target !== null && target.nonce === asked.nonce && store.getState().syntaxTarget === target) store.setState({ syntaxTarget: null });
  }, [asked, target, store]);
  // Demande faite pour une autre vidéo, ou vue fermée avant la réponse : abandonnée.
  useEffect(() => {
    if (target !== null && target.video !== video) store.setState({ syntaxTarget: null });
  }, [target, video, store]);
  useEffect(() => () => store.setState({ syntaxTarget: null }), [store]);
  useEffect(() => {
    if (focusRow === null) return;
    const tree = rawRef.current?.querySelector<HTMLElement>(`[data-testid="syntax-tree-${focusRow.pane}"]`);
    // Son infobulle couvrirait l'arbre du dessous.
    if (tree != null) focusQuietly(tree, { preventScroll: true });
  }, [focusRow]);

  /** « Message » d'une ligne de la fiche. */
  const showMessage = (seq: number): void => {
    if (session === null) return;
    setNote(null);
    revealSeq(client, store, session, seq).then(
      (ok) => {
        if (!ok) say({ kind: "message-gone" });
      },
      (e: unknown) => say({ kind: "failure", failure: asFailure(e) }),
    );
  };
  /** Message d'une ligne en faute de la vue brute ; absent du rapport : la raison. */
  const showFault = (row: SyntaxRow): void => {
    const node = row.node === null ? undefined : row.unit.tree.nodes[row.node];
    if (session === null || video === null || node?.fault == null) return;
    const ids = [node.fault, ...node.more_faults].map((f) => f.id);
    setNote(null);
    revealFault(client, store, session, { video, decodeIdx: row.unit.decodeIdx, ids }).then(
      (ok) => {
        if (ok) return;
        say({ kind: latestNow.current?.check.pass.type === "done" ? "message-none" : "unchecked" });
      },
      (e: unknown) => say({ kind: "failure", failure: asFailure(e) }),
    );
  };

  useShortcuts([
    { keys: SYNTAX_SHORTCUTS.base, run: () => setHex((h) => !h) },
    { keys: SYNTAX_SHORTCUTS.search, run: () => searchRef.current?.focus() },
    { keys: SYNTAX_SHORTCUTS.next, run: () => stepMatch(1) },
    { keys: SYNTAX_SHORTCUTS.expand, run: () => expandAll(true) },
    { keys: SYNTAX_SHORTCUTS.collapse, run: () => expandAll(false) },
    { keys: SYNTAX_SHORTCUTS.collapseAlt, run: () => expandAll(false) },
    { keys: SYNTAX_SHORTCUTS.hex, run: toggleHex },
    { keys: SYNTAX_SHORTCUTS.raw, run: toggleRaw },
  ]);

  // Élément sélectionné et son unité.
  const selRef = useMemo((): { unit: UnitEntry; node: number | null } | null => {
    if (selected === null) return null;
    const [uk, nk] = selected.key.split(":");
    const unit = allUnits.find((u) => u.key === uk);
    if (unit === undefined) return null;
    return { unit, node: nk === undefined ? null : Number(nk) };
  }, [selected, allUnits]);
  const selNode = selRef === null || selRef.node === null ? null : (selRef.unit.tree.nodes[selRef.node] ?? null);

  /** Message du journal qui dit pourquoi les unités d'un jeu ne sont pas situées. */
  const unknownText = (set: ActiveParamView): string => {
    const m = lifecycle.findLast(
      (x) =>
        x.message.id === "lifecycle-param-units-unknown" &&
        paramNumber(x.message.params, "carrier") === set.decode_idx &&
        paramNumber(x.message.params, "video") === frame?.video,
    );
    return m === undefined ? t("syntax-units-unknown") : `${t("syntax-units-unknown")} ${msg(m.message)}`;
  };

  // Octets de l'unité sélectionnée (après la syntaxe de l'image courante). « Réessayer » relance
  // aussi `syntax_frame` (même `attempt`) : une AU qui n'est plus gardée (`AuNotLoaded`) est relue.
  const frameReady = frameQ.status === "ready" && fresh !== null;
  const bytesReq =
    showHex && frameQ.status === "ready" && fresh !== null && session !== null && selRef !== null && selRef.unit.auOffset !== null
      ? { session, video: fresh.video, decode_idx: selRef.unit.decodeIdx }
      : null;
  const bytes = useSyntaxBytes(bytesReq, attempt);

  // Contrôle de syntaxe de tout le fichier.
  const job = syntaxJob(jobs);
  const check = useSessionAction(session);
  const launchState = check.state;
  const startCheck = (): void => check.run((s) => client.answer("start_analysis", { session: s, kinds: ["syntax"] }));

  // Lignes : textes et infobulles.
  const view = rowViewer({ t, msg, n, hex, upper, codec, unknownText });

  const onActivate = (row: SyntaxRow): void => {
    const pane = row.unit.pane;
    setActive((a) => ({ ...(a.owner === frameKey ? a : { params: null, au: null }), owner: frameKey, [pane]: row.key }));
    setSelection({ owner: frameKey, key: row.key, pane });
  };
  const onToggle = (row: SyntaxRow, open: boolean): void => {
    setExp(toggled(exp, row.key, open));
    onActivate(row);
  };

  // Vue brute, et octets sous la fiche.
  let body: ReactNode;
  let hexPanel: ReactNode = null;
  const retry = (): void => setAttempt((a) => a + 1);
  if (current === null) {
    body = <EmptyState led="off" title={t("syntax-empty")} body={t("syntax-empty-body")} />;
  } else if (failed !== null) {
    // Lecture en échec : ni les arbres d'une image précédente ni la vue hexadécimale.
    body = <ViewError error={failed} onRetry={retry} />;
  } else if (missing !== null) {
    body = <NotIndexedState presIdx={current.presIdx} missing={missing} bodyId="syntax-not-indexed-body" />;
  } else if (frame === null) {
    body = <LoadingState />;
  } else {
    const loading = fresh === null || frameQ.status === "loading" || itemQ.status === "loading";
    const paramSub = frame.active.length === 0 ? t("syntax-no-params") : frame.active.map(setLabel).join(" · ");
    const auSub = [
      t("syntax-au-sub", { pres: n(frame.pres_idx), decode: n(frame.decode_idx) }),
      t("syntax-au-units", { n: frame.units.length, count: n(frame.units.length) }),
      t("syntax-unit-bytes", { n: frame.size, count: n(frame.size) }),
    ].join(" · ");
    const unknownSets = frame.active.filter((a) => !a.offset_known);
    const paramNotes =
      unknownSets.length === 0 ? null : (
        <div className="sx-notes">
          {unknownSets.map((a) => (
            <p key={`${a.kind}${a.id}`} className="sx-note" role="note" data-testid="syntax-note-units-unknown">
              <Led state="warn" size={11} label={t(LED_LABEL_IDS.warn)} />
              <span>{`${setLabel(a)} — ${unknownText(a)}`}</span>
            </p>
          ))}
        </div>
      );
    const auNoteList: { id: string; led: LedState; text: string }[] = [];
    if (frame.omitted > 0) {
      auNoteList.push({
        id: "omitted",
        led: "info",
        text: t("syntax-omitted", { n: frame.omitted, count: n(frame.omitted), max: n(MAX_DETAILED_UNITS) }),
      });
    }
    if (!frame.interpretable) auNoteList.push({ id: "not-interpretable", led: "warn", text: t("syntax-not-interpretable") });
    if (frame.damaged) auNoteList.push({ id: "damaged", led: "warn", text: t("syntax-damaged") });
    const auNotes =
      auNoteList.length === 0 ? null : (
        <div className="sx-notes">
          {auNoteList.map((x) => (
            <p key={x.id} className="sx-note" role="note" data-testid={`syntax-note-${x.id}`}>
              <Led state={x.led} size={11} label={t(LED_LABEL_IDS[x.led])} />
              <span>{x.text}</span>
            </p>
          ))}
        </div>
      );

    // Vue hexadécimale : unité de l'élément sélectionné.
    let hexUnit: HexUnit | null = null;
    let hexStatus: ReactNode = null;
    if (selRef === null) hexStatus = t(showRaw ? "hex-pick" : "hex-pick-raw");
    else if (selRef.unit.auOffset === null) {
      hexStatus = selRef.unit.set !== null && !selRef.unit.set.offset_known ? unknownText(selRef.unit.set) : t("syntax-set-not-in-au");
    } else {
      hexUnit = { key: selRef.unit.key, auOffset: selRef.unit.auOffset, length: selRef.unit.tree.stream_len, emulation: selRef.unit.tree.emulation };
      if (!frameReady || bytes.status === "loading" || bytes.status === "idle") hexStatus = t("state-loading");
      else if (bytes.status === "error") {
        hexStatus = (
          <span className="sx-hex-fail" role="alert">
            {failureText(bytes.error).message}{" "}
            <button type="button" className="button button-secondary" data-testid="hex-retry" onClick={retry}>
              {t("action-retry")}
            </button>
          </span>
        );
      }
    }
    const hexBytes = bytes.status === "ready" ? bytes.bytes : null;

    body = (
      <>
        <SyntaxColumns />
        <div className="sx-panes">
          <SyntaxPane
            pane="params"
            title={t("syntax-params-title")}
            sub={paramSub}
            subRaw={frame.active.length > 0}
            notes={paramNotes}
            rows={paramRows}
            view={view}
            activeKey={activeOf("params")}
            selectedKey={selected?.key ?? null}
            matches={matchKeys}
            busy={loading}
            folded={paramsFolded}
            onFold={() => setParamsFolded((f) => !f)}
            onActivate={onActivate}
            onToggle={onToggle}
            onMessage={showFault}
          />
          <SyntaxPane
            pane="au"
            title={t("syntax-au-title")}
            sub={auSub}
            pres={frame.pres_idx}
            notes={auNotes}
            rows={auRows}
            view={view}
            activeKey={activeOf("au")}
            selectedKey={selected?.key ?? null}
            matches={matchKeys}
            busy={loading}
            onActivate={onActivate}
            onToggle={onToggle}
            onMessage={showFault}
          />
        </div>
      </>
    );
    if (showHex) {
      hexPanel = (
        <div className="sx-hex" style={selRef === null ? undefined : { height: compact ? 92 : 150 }}>
          <HexView
            unit={hexUnit}
            bytes={hexBytes}
            node={selNode}
            upper={upper}
            status={hexStatus}
            onPick={(rel) => {
              if (selRef === null) return;
              const k = firstNodeStartingIn(rel, selRef.unit.tree.nodes, selRef.unit.tree.emulation);
              if (k !== null) reveal({ unit: selRef.unit, node: k });
            }}
          />
        </div>
      );
    }
  }

  // Base : un seul arrêt de tabulation, flèches pour passer de l'une à l'autre.
  const onBaseKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const dir = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (dir === 0) return;
    e.preventDefault();
    const next = !hex;
    setHex(next);
    e.currentTarget.querySelector<HTMLElement>(`[data-testid="syntax-base-${next ? "hex" : "dec"}"]`)?.focus();
  };

  const baseSwitch = (
    <Tooltip content={t("syntax-base-tip")} shortcut={SYNTAX_SHORTCUTS.base}>
      <div role="radiogroup" aria-label={t("syntax-base")} className="sx-base" onKeyDown={onBaseKey}>
        {(["dec", "hex"] as const).map((b) => (
          <button
            key={b}
            type="button"
            role="radio"
            aria-checked={hex === (b === "hex")}
            tabIndex={hex === (b === "hex") ? 0 : -1}
            className={hex === (b === "hex") ? "sx-base-b sx-base-on" : "sx-base-b"}
            data-testid={`syntax-base-${b}`}
            onClick={() => setHex(b === "hex")}
          >
            {t(`syntax-base-${b}`)}
          </button>
        ))}
      </div>
    </Tooltip>
  );

  const pressed = (on: boolean): string => (on ? "sx-tool sx-tool-on" : "sx-tool");
  const counter = query.trim() === "" ? "" : matches.length === 0 ? t("syntax-search-none") : `${matchAt + 1} / ${matches.length}`;

  const showField = (f: FieldTarget): void => {
    if (video !== null) store.getState().openSyntaxField({ video, decodeIdx: f.decode_idx, kind: f.kind, id: f.id, field: f.field });
  };
  /** Vidéo à décrire (sans elle, la fiche occupe tout l'onglet pour le dire). */
  const hasVideo = current !== null || (videos !== null && videos.length > 0);
  // La fiche dit déjà où en est le contrôle et le lance ; toutes ses règles coupées, il ne reste à lancer
  // d'ici que le contrôle de la syntaxe seule.
  const syntaxOnly = sheet === null || sheet.latest?.wait === "no_rule";

  return (
    <div className="sx" data-testid="syntax-view" tabIndex={-1} data-check-focus>
      <div role="toolbar" aria-label={t("syntax-toolbar")} className="sx-toolbar">
        <label className="sx-search">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
            <path d="M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4-4" />
          </svg>
          <Tooltip content={t("syntax-search-tip")} shortcut={SYNTAX_SHORTCUTS.search}>
            <input
              ref={searchRef}
              type="search"
              className="sx-search-input mono"
              aria-label={t("syntax-search")}
              data-testid="syntax-search"
              value={query}
              spellCheck={false}
              onChange={(e) => onSearch(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === "F3") {
                  e.preventDefault();
                  stepMatch(e.shiftKey ? -1 : 1);
                }
              }}
            />
          </Tooltip>
          <span className="sx-search-count" data-testid="syntax-search-count" aria-live="polite">
            {counter}
          </span>
        </label>
        <Tooltip content={t("syntax-expand-tip")} shortcut={SYNTAX_SHORTCUTS.expand}>
          <button type="button" className="sx-tool" data-testid="syntax-expand" onClick={() => expandAll(true)}>
            <ToolIcon d="M7 9l5-5 5 5M7 15l5 5 5-5" />
            {t("syntax-expand")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-collapse-tip")} shortcut={SYNTAX_SHORTCUTS.collapse}>
          <button type="button" className="sx-tool" data-testid="syntax-collapse" onClick={() => expandAll(false)}>
            <ToolIcon d="M7 4l5 5 5-5M7 20l5-5 5 5" />
            {t("syntax-collapse")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-hex-tip")} shortcut={SYNTAX_SHORTCUTS.hex}>
          <button type="button" className={pressed(showHex)} aria-pressed={showHex} data-testid="syntax-hex-toggle" onClick={toggleHex}>
            <ToolIcon d="M4 5h16v14H4zM8 9h2M8 12h2M8 15h2M13 9h3M13 12h3M13 15h3" />
            {t("syntax-hex")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-raw-tip")} shortcut={SYNTAX_SHORTCUTS.raw}>
          <button ref={rawToggle} type="button" className={pressed(showRaw)} aria-pressed={showRaw} data-testid="syntax-raw-toggle" onClick={toggleRaw}>
            <ToolIcon d="M4 5h16v14H4zM13 5v14M16 9h2M16 12h2M16 15h2" />
            {t("syntax-raw")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-next-fault-tip")}>
          <button type="button" className="sx-tool" data-testid="syntax-next-fault" disabled={faults.length === 0} onClick={nextFault}>
            <ToolIcon d="M10 6l6 6-6 6M5 6v8M5 18v0.5" />
            {t("syntax-next-fault")}
          </button>
        </Tooltip>
        <div className="sx-spacer" />
        {syntaxOnly && <CheckStatus job={job} launch={launchState} enabled={session !== null} onStart={startCheck} t={t} n={n} failureText={failureText} />}
      </div>
      {said !== null && (
        <div className="sx-said" role="alert" data-testid="syntax-link-note">
          <Led state="info" size={11} label={t(LED_LABEL_IDS.info)} />
          <span className="sx-said-text">{sayText(said)}</span>
          {said.kind === "unchecked" && now !== null && <CheckActions sheet={now.check} testId="syntax-note-launch" />}
          <button type="button" className="sx-tool" onClick={() => setNote(null)}>
            {t("action-close")}
          </button>
        </div>
      )}
      {session === null ? (
        <div className="sx-body">
          <EmptyState led="off" title={t("syntax-empty")} body={t("syntax-empty-body")} />
        </div>
      ) : (
        <div className="sx-body">
          <div className="sx-main">
            <section className="sx-sheet" aria-label={t("sheet-title")}>
              <VideoSheet onField={showField} onMessage={showMessage} />
            </section>
            {showRaw && hasVideo && (
              <section ref={rawRef} className="sx-raw" aria-label={t("syntax-raw")} data-testid="syntax-raw">
                <div className="sx-raw-head">
                  <span className="sx-pane-title">{t("syntax-raw")}</span>
                  <span className="sx-pane-sub">{t("syntax-legend")}</span>
                  {baseSwitch}
                </div>
                {body}
              </section>
            )}
          </div>
          {hexPanel}
        </div>
      )}
    </div>
  );
}

function ToolIcon({ d }: { d: string }): JSX.Element {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={d} />
    </svg>
  );
}
