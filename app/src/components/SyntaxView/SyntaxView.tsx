// Vue Syntaxe (SyntaxView.dc.html) : à gauche les jeux de paramètres en vigueur pour l'image
// courante, à droite les unités de son access unit dans l'ordre du flux (SYN.TREE.01), colonnes
// élément, valeur, longueur et offset en bits depuis le début de l'unité, interprétation
// (SYN.TREE.02) ; bascule décimal / hexadécimal des valeurs (SYN.VIEW.01) ; recherche par nom qui
// met en évidence et déplie les parents, tout déplier, tout replier (SYN.VIEW.02) ; vue
// hexadécimale synchronisée (SYN.VIEW.03, `HexView`) ; éléments en faute en couleur de leur gravité,
// règle(s) violée(s) en infobulle (SYN.ERR.01) ; noms normatifs jamais traduits, infobulles
// traduites (I18N.TERMS.01). Tout vient de `syntax_frame` (et `syntax_bytes`) : unités non détaillées
// (`omitted`), arbres bornés (feuilles `not_detailed_data`), place inconnue des unités d'un jeu
// (`offset_known`) sont dits, jamais devinés. Le contrôle de syntaxe de tout le fichier (messages
// au rapport) se lance d'ici (`start_analysis`).
import { MAX_DETAILED_UNITS, type ActiveParamView, type ParamValue, type SyntaxFrame } from "@contract";
import { useMemo, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useEngineQuery, type QueryState } from "../../hooks/useEngineQuery";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { firstNodeStartingIn } from "../../syntax/bits";
import { EmptyState, LoadingState, ViewError, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { HexView, type HexUnit } from "../HexView/HexView";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { CheckStatus, syntaxJob } from "./CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";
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
import { SyntaxPane } from "./SyntaxPane";
import { useSyntaxBytes } from "./useSyntaxBytes";
import "./SyntaxView.css";

/** Raccourcis de la vue (maquette). */
export const SYNTAX_SHORTCUTS = {
  base: "Ctrl+H",
  search: "Ctrl+F",
  next: "F3",
  expand: "Ctrl+Shift++",
  collapse: "Ctrl+Shift+-",
  hex: "Ctrl+Shift+H",
} as const;

/** Valeur d'un paramètre de message, en nombre (identifiant d'image, piste). */
function paramNumber(params: [string, ParamValue][], key: string): number | null {
  const v = params.find(([k]) => k === key)?.[1];
  return v !== undefined && v.type !== "text" ? v.value : null;
}

/** Valeur à afficher : la réponse, sinon la précédente de la même session. */
function valueOf<T>(q: QueryState<T>): T | null {
  switch (q.status) {
    case "idle":
      return null;
    case "ready":
      return q.value;
    default:
      return q.previous;
  }
}

export function SyntaxView({ compact = false }: { compact?: boolean }): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const failureText = useFailureText();
  const client = useClient();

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
  const codec = useApp((s) => s.session?.file?.videos.find((v) => v.video === video)?.codec ?? null);

  const [attempt, setAttempt] = useState(0);
  const base = session !== null && video !== null ? { session, video } : null;
  // Images publiées de la piste : la fenêtre est relue quand l'index avance tant qu'elle ne
  // contient pas l'image courante (image pas encore publiée, ou détail de son AU pas encore en base).
  const published = useApp((s) => s.published.find((p) => p.video === video)?.published ?? null);
  // Image courante trouvée absente de la fenêtre (clé session:piste:image), en attente de l'index.
  const [waiting, setWaiting] = useState<string | null>(null);
  const imageKey = base !== null && presIdx !== null ? `${base.session}:${base.video}:${presIdx}` : null;
  const waitIndex = imageKey !== null && waiting === imageKey;
  // Rang de décodage de l'image courante.
  const itemQ = useEngineQuery(
    "frames_window",
    base !== null && presIdx !== null ? { ...base, mode: "all", pres_idx: presIdx, count: 1 } : null,
    { attempt, version: waitIndex ? String(published ?? "") : "" },
  );
  const item = valueOf(itemQ)?.items.find((i) => i.pres_idx === presIdx) ?? null;
  // Fenêtre lue sans l'image courante : image pas encore indexée (dit, jamais « en cours »), aussi
  // pendant la relecture qui suit l'avancée de l'index.
  if (itemQ.status === "ready" && (item === null) !== waitIndex) setWaiting(item === null ? imageKey : null);
  const notIndexed = (itemQ.status === "ready" && item === null) || (waitIndex && itemQ.status === "loading");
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
  const [showHex, setShowHex] = useState(true);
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
    reveal(first, withMatchesOpen(exp, found));
  };
  const stepMatch = (d: number): void => {
    if (matches.length === 0) return;
    const i = (((matchAt + d) % matches.length) + matches.length) % matches.length;
    setMatchAt(i);
    const m = matches[i];
    if (m !== undefined) reveal(m);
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
    if (target !== undefined) reveal(target);
  };

  useShortcuts([
    { keys: SYNTAX_SHORTCUTS.base, run: () => setHex((h) => !h) },
    { keys: SYNTAX_SHORTCUTS.search, run: () => searchRef.current?.focus() },
    { keys: SYNTAX_SHORTCUTS.next, run: () => stepMatch(1) },
    { keys: SYNTAX_SHORTCUTS.expand, run: () => setExp({ all: true, flipped: new Set() }) },
    { keys: SYNTAX_SHORTCUTS.collapse, run: () => setExp({ all: false, flipped: new Set() }) },
    { keys: "Ctrl+Shift+_", run: () => setExp({ all: false, flipped: new Set() }) },
    { keys: SYNTAX_SHORTCUTS.hex, run: () => setShowHex((h) => !h) },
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
  const [launch, setLaunch] = useState<{ session: number; state: "sent" | Failure } | null>(null);
  const launchState = launch !== null && launch.session === session ? launch.state : null;
  const startCheck = (): void => {
    if (session === null) return;
    setLaunch({ session, state: "sent" });
    client.answer("start_analysis", { session, kinds: ["syntax"] }).then(
      () => setLaunch((x) => (x !== null && x.session === session ? null : x)),
      (e: unknown) => {
        const error = e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
        setLaunch((x) => (x !== null && x.session === session ? { session, state: error } : x));
      },
    );
  };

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

  // Corps.
  let body: ReactNode;
  const retry = (): void => setAttempt((a) => a + 1);
  if (session === null || current === null) {
    body = <EmptyState led="off" title={t("syntax-empty")} body={t("syntax-empty-body")} />;
  } else if (failed !== null) {
    // Lecture en échec : ni les arbres d'une image précédente ni la vue hexadécimale.
    body = <ViewError error={failed} onRetry={retry} />;
  } else if (notIndexed) {
    body = (
      <EmptyState
        led="info"
        title={t("syntax-not-indexed", { n: n(current.presIdx) })}
        body={t("syntax-not-indexed-body")}
      />
    );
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
    if (selRef === null) hexStatus = t("hex-pick");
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
            onActivate={onActivate}
            onToggle={onToggle}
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
          />
        </div>
        {showHex && (
          <div className="sx-hex" style={{ height: compact ? 120 : 150 }}>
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
        )}
      </>
    );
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

  const pressed = (on: boolean): string => (on ? "sx-tool sx-tool-on" : "sx-tool");
  const counter = query.trim() === "" ? "" : matches.length === 0 ? t("syntax-search-none") : `${matchAt + 1} / ${matches.length}`;

  return (
    <div className="sx" data-testid="syntax-view">
      <div role="toolbar" aria-label={t("syntax-toolbar")} className="sx-toolbar">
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
          <button type="button" className="sx-tool" data-testid="syntax-expand" onClick={() => setExp({ all: true, flipped: new Set() })}>
            <ToolIcon d="M7 9l5-5 5 5M7 15l5 5 5-5" />
            {t("syntax-expand")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-collapse-tip")} shortcut={SYNTAX_SHORTCUTS.collapse}>
          <button type="button" className="sx-tool" data-testid="syntax-collapse" onClick={() => setExp({ all: false, flipped: new Set() })}>
            <ToolIcon d="M7 4l5 5 5-5M7 20l5-5 5 5" />
            {t("syntax-collapse")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-hex-tip")} shortcut={SYNTAX_SHORTCUTS.hex}>
          <button type="button" className={pressed(showHex)} aria-pressed={showHex} data-testid="syntax-hex-toggle" onClick={() => setShowHex((h) => !h)}>
            <ToolIcon d="M4 5h16v14H4zM8 9h2M8 12h2M8 15h2M13 9h3M13 12h3M13 15h3" />
            {t("syntax-hex")}
          </button>
        </Tooltip>
        <Tooltip content={t("syntax-next-fault-tip")}>
          <button type="button" className="sx-tool" data-testid="syntax-next-fault" disabled={faults.length === 0} onClick={nextFault}>
            <ToolIcon d="M10 6l6 6-6 6M5 6v8M5 18v0.5" />
            {t("syntax-next-fault")}
          </button>
        </Tooltip>
        <div className="sx-spacer" />
        <CheckStatus job={job} launch={launchState} enabled={session !== null} onStart={startCheck} t={t} n={n} failureText={failureText} />
        <span className="sx-legend">{t("syntax-legend")}</span>
      </div>
      <div className="sx-body">{body}</div>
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
