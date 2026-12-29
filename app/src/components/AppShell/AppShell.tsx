// Coque de l'écran principal (Main.dc.html, Portable.dc.html) : barre de titre et d'outils, arbre
// de structure à gauche, onglets et vue au centre, panneau Données à droite, vignettes puis rapport
// en bas, barre d'état (UI.LAYOUT.01). Panneaux redimensionnables par des séparateurs de 1 px et
// masquables (Ctrl+1/2/3, réduits à un rail), disposition gardée dans les préférences
// (UI.LAYOUT.02) ; repliés par défaut sur un écran étroit (UI.LAYOUT.03). Les vues des tâches
// suivantes se posent dans les emplacements (`data-testid` : panel-structure, view, panel-data,
// thumbnails, panel-report, statusbar). N'existe qu'avec un fichier ouvert (sinon : accueil) ;
// l'ouverture et ses dialogues sont communs aux deux écrans (`OpenFlowProvider`) ; un fichier qui
// survole la fenêtre surligne l'écran (`data-dragging`) avant d'être déposé (remplace le fichier courant).
// « Exporter la vue » (RPT.EXPORT.01) : contenu de la vue courante (`viewToExport`), structure ou
// données de l'image, figés au choix de l'entrée du menu puis exportés par le dialogue d'export ;
// inactif, avec sa raison, sur la vue Vidéo (une image décodée n'a pas de contenu exportable).
import { useAnyModal } from "../Dialog/modal";
import type { ExportedView, SessionId, StructureNode } from "@contract";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type JSX, type ReactNode } from "react";
import {
  Group,
  Panel,
  Separator,
  useGroupRef,
  type Layout,
  type LayoutChangedMeta,
} from "react-resizable-panels";
import { useLow } from "../../hooks/useLow";
import { useShortcuts, type Shortcut } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { asFailure } from "../../api/errors";
import type { Failure } from "../EmptyState/EmptyState";
import type { PanelHidden, UiPrefs } from "../../store/prefs";
import { AnalysisBanner } from "../AnalysisBanner/AnalysisBanner";
import { DataPanel } from "../DataPanel/DataPanel";
import { ALT_TABS, TabBar, tabDomId } from "../Tabs/Tabs";
import { MVP_TABS, defaultTabFor, tabsFor, type SelectionKind } from "../Tabs/tabs";
import { useTabLeds } from "../Tabs/useTabLeds";
import { useOpenFlow } from "../OpenDialog/openFlow";
import { ExportDialog, type ExportSource } from "../ExportDialog/ExportDialog";
import type { MenuItem } from "../TitleBar/Menu";
import { pidsOf, trFilterPids } from "../TransportView/indicators";
import { SETTINGS_SHORTCUT, sectionOfTab, useSettingsFlow } from "../SettingsDialog/settingsFlow";
import { PANEL_SHORTCUTS, TitleBar } from "../TitleBar/TitleBar";
import { Icon } from "../TitleBar/icons";
import { EXPORT_SHORTCUT, ReportTable } from "../ReportTable/ReportTable";
import { StatusBar } from "../StatusBar/StatusBar";
import { StructureRail, StructureTree } from "../StructureTree/StructureTree";
import { SheetProvider } from "../VideoSheet/SheetProvider";
import { SyntaxView } from "../SyntaxView/SyntaxView";
import { TimingView } from "../TimingView/TimingView";
import { TransportView } from "../TransportView/TransportView";
import { BitrateView } from "../BitrateView/BitrateView";
import { useStructure } from "../StructureTree/useStructure";
import { isDash } from "../StructureTree/dash";
import { LED_OF_STATE, analyzedOf, bmffSource, isDashRendition } from "../StructureTree/tree";
import { SegmentsView } from "../SegmentsView/SegmentsView";
import { BoxesView } from "../BoxesView/BoxesView";
import { FragmentInitPrompt, INIT_SHORTCUT } from "../FragmentInitPrompt/FragmentInitPrompt";
import { VariantsSummary } from "../VariantsSummary/VariantsSummary";
import { ManifestView } from "../ManifestView/ManifestView";
import { useReconstructed } from "../ManifestView/useReconstructed";
import type { ReportOtt } from "../ReportTable/ReportTable";
import { manifestKept, timingOf } from "../../store/app";
import { ThumbnailBar, type NavActions } from "../ThumbnailBar/ThumbnailBar";
import { Tooltip } from "../Tooltip/Tooltip";
import { VideoView } from "../VideoView/VideoView";
import { NARROW_WIDTH, PANEL_IDS, afterUserResize, chosenSizes, hiddenNow, layoutFor, shownHidden, shownLayout, type PanelId } from "./layout";
import { StreamHead } from "./StreamHead";
import { fedByTransport, transportRunning } from "./exportPartial";
import "./AppShell.css";

/** Genre d'un flux de l'arbre, cherché par PID. */
function streamKind(node: StructureNode, pid: number): SelectionKind {
  const k = node.kind;
  // Piste MP4 (M8b) : cherchée par son track_ID.
  if ((k.type === "stream" && k.pid === pid) || (k.type === "track" && k.track_id === pid)) {
    if (k.kind.type === "video") return "video";
    return k.kind.type === "audio" ? "audio" : "data";
  }
  for (const child of node.children) {
    const found = streamKind(child, pid);
    if (found !== null) return found;
  }
  return null;
}

/** État des vues que l'export d'une vue relit, figé au choix de l'export. */
export interface ViewExportContext {
  /** Image courante : piste et rang de décodage ; `null` sans image courante. */
  frame: { video: number; decodeIdx: number } | null;
  /** PID du filtre de la vue Transport (vide : aucun filtre). */
  trPids: number[];
  /** Fenêtre des statistiques de la vue Débits (ms). */
  bitrateWindowMs: number;
  /** Onglet Timing : vidéo, piste audio et fenêtre choisies (`null` : celle du moteur, tout le fichier). */
  timing?: { video: number; audio: number | null; window: readonly [number, number] | null } | null;
}

/**
 * Contenu exporté par « Exporter la vue » pour l'onglet `tab` : Syntaxe ⇒ arbres de l'image
 * courante, Transport ⇒ résumé TR 101 290 sous le filtre de la vue, Débits ⇒ statistiques sur la
 * fenêtre choisie, Timing ⇒ images de la fenêtre et défauts de la vidéo. `null` : rien à exporter (Vidéo, Syntaxe sans image courante, onglet inconnu).
 */
export function viewToExport(tab: string | null, ctx: ViewExportContext): ExportedView | null {
  switch (tab) {
    case "syntax":
      return ctx.frame === null ? null : { type: "syntax_tree", video: ctx.frame.video, decode_idx: ctx.frame.decodeIdx };
    case "transport":
      return { type: "tr_summary", pids: ctx.trPids };
    case "bitrate":
      return { type: "bitrates", window_ms: ctx.bitrateWindowMs };
    case "timing": {
      if (ctx.timing == null) return null;
      const { video, audio, window } = ctx.timing;
      return { type: "timing", video, ...(audio === null ? {} : { audio }), ...(window === null ? {} : { from: window[0], to: window[1] }) };
    }
    default:
      return null;
  }
}

/** Ce que propose le menu d'export : la vue courante, la structure, les données de l'image. */
type ExportChoice = "view" | "structure" | "frame";

/** Fenêtre étroite (moins de `NARROW_WIDTH` px), suivie. */
export function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(() => window.innerWidth < NARROW_WIDTH);
  useEffect(() => {
    const onResize = (): void => setNarrow(window.innerWidth < NARROW_WIDTH);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return narrow;
}

/** Emplacement d'une vue : région nommée, atteignable au clavier, avec son infobulle. */
function Region({
  id,
  labelId,
  className,
  folded = false,
  children,
}: {
  id: string;
  labelId: string;
  className?: string;
  /** Contenu gardé (filtres, défilement), ni vu ni atteint. */
  folded?: boolean;
  children?: ReactNode;
}): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t(`${labelId}-tip`)} hover={false}>
      <section
        className={`region ${className ?? ""}`}
        data-testid={id}
        aria-label={t(labelId)}
        tabIndex={0}
        inert={folded}
        style={folded ? FOLDED : undefined}
      >
        {children}
      </section>
    </Tooltip>
  );
}

/** Région repliée mais gardée : sa mise en page reste (`display: none` perdrait le défilement). */
const FOLDED = { visibility: "hidden" } as const;

/** Style de la rangée des panneaux (constante : même objet à chaque rendu). */
const ROW_HEIGHT = { height: "auto" } as const;

/** Rail d'un panneau masqué : bouton qui le réaffiche. */
function Rail({ id, onShow }: { id: PanelId; onShow: () => void }): JSX.Element {
  const t = useT();
  return (
    <div className={`rail rail-${id}`} data-testid={`rail-${id}`}>
      <Tooltip content={t(`panel-${id}-tip`)} shortcut={PANEL_SHORTCUTS[id]}>
        <button type="button" className="rail-button" aria-label={t(`rail-${id}`)} aria-expanded={false} onClick={onShow}>
          <Icon name={id} />
        </button>
      </Tooltip>
    </div>
  );
}

/** Séparateur de 1 px entre deux panneaux, avec son infobulle. */
function PanelSeparator(): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t("separator-tip")}>
      <Separator className="separator" />
    </Tooltip>
  );
}

/** Écran principal ; l'état de la fiche y est lu une fois pour la fiche, la barre d'état et le rapport. */
export function AppShell(): JSX.Element {
  return (
    <SheetProvider>
      <Shell />
    </SheetProvider>
  );
}

function Shell(): JSX.Element {
  const t = useT();
  const store = useAppStore();
  const flow = useOpenFlow();
  const settings = useSettingsFlow();
  const session = useApp((s) => s.session);
  const sessionId = useApp((s) => s.sessionId);
  const selection = useApp((s) => s.selection);
  const prefs = useApp((s) => s.prefs);
  const updatePrefs = (p: Partial<UiPrefs>): void => store.getState().updatePrefs(p);
  const narrow = useNarrow();
  // Arbre de structure : une lecture pour l'arbre, son rail et le genre du flux sélectionné.
  const structure = useStructure();
  const sessionReady = session?.state === "ready" && sessionId !== null;
  // Session prête dont l'arbre n'est pas encore lu, celui d'avant l'analyse restant montré : attente.
  const ready = sessionReady && !structure.held;
  const tree = structure.state;
  const root =
    tree.status === "ready" ? tree.value.root : tree.status === "idle" ? null : (tree.previous?.root ?? null);
  const hexUpper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  let kind: SelectionKind = null;
  if (ready) {
    if (selection.video !== null) kind = "video";
    else if (selection.pid !== null) kind = (root === null ? null : streamKind(root, selection.pid)) ?? "ts";
    else kind = "ts";
  }
  // Manifeste (UI.SEG.TAB.01) : onglet Variantes, et Segments dès qu'une variante ou un rendu est
  // analysé. Pendant l'attente d'une reconstitution, le moteur sert l'arbre du manifeste : la
  // synthèse des variantes reste affichée (attente et « Annuler » sur la ligne de la variante). Les
  // onglets et la vue restent aussi entre `closed` de la session d'avant et l'arbre de la nouvelle, et
  // sous le dialogue d'une analyse en échec.
  const kept = useApp(manifestKept);
  const manifest = root?.kind.type === "manifest" && (sessionReady || kept) ? root : null;
  const analyzedNode = manifest === null || !ready ? null : analyzedOf(manifest);
  // Source ISO BMFF (M8b) : onglets et onglet par défaut de `Main.dc.html`.
  const source = bmffSource(root);
  // Le moteur ne lit que la table des segments : Representation audio, ou variante sans média
  // lisible (racine `other`, le lecteur du manifeste, au lieu d'un flux ou d'un MP4).
  const noMedia = useApp((s) => s.session?.file?.root.type === "other");
  const tableRep = isDashRendition(analyzedNode) || (manifest !== null && noMedia) ? (analyzedNode?.id ?? null) : null;
  const tabs = tabsFor({ kind }, MVP_TABS, manifest === null ? null : { analyzed: analyzedNode !== null, tableOnly: tableRep !== null, dash: isDash(manifest) }, source);
  const tabLeds = useTabLeds(ready ? sessionId : null);
  const leds = {
    ...tabLeds,
    ...(manifest === null ? {} : { variants: LED_OF_STATE[manifest.state] }),
    ...(analyzedNode === null ? {} : { segments: LED_OF_STATE[analyzedNode.state] }),
  };
  const [chosenTab, setChosenTab] = useState<string | null>(null);
  // Onglet demandé par une autre vue (losange de la barre de position, liens du panneau Données).
  const viewRequest = useApp((s) => s.viewRequest);
  const [seenView, setSeenView] = useState(() => store.getState().viewRequest?.nonce ?? null);
  if (viewRequest !== null && viewRequest.nonce !== seenView) {
    setSeenView(viewRequest.nonce);
    setChosenTab(viewRequest.tab);
  }
  // Representation d'un MPD sans autre contenu que sa table, tout juste analysée : l'onglet choisi
  // avant cède à ses segments, premier onglet (DASH.VAR.03) ; un choix fait ensuite est gardé, retour
  // d'une autre analyse (annulée, en échec) compris : rien n'est jugé pendant l'attente, ni avant que
  // le fichier de la session soit connu.
  const [seenTable, setSeenTable] = useState<string | null>(null);
  const settled = ready && session.file !== null;
  if (settled && tableRep !== seenTable) {
    setSeenTable(tableRep);
    // MPD seulement : une variante HLS garde l'onglet d'où elle est analysée (Ruling 29 de M8a).
    if (tableRep !== null && isDash(manifest)) setChosenTab(null);
  }
  // Rapport d'un manifeste (RPT.POS.01, HLS.RECON.07) : un message de manifeste ouvre la vue
  // Manifeste à sa ligne ; les messages des segments reconstitués sont marqués.
  const reconstructed = useReconstructed(analyzedNode);
  const reportOtt: ReportOtt | null =
    manifest === null
      ? null
      : {
          manifest,
          reconstructed,
          openManifest: (pos) => {
            store.getState().showManifest(pos.playlist, pos.line, pos.path);
            setChosenTab("manifest");
          },
        };
  // Fragment ouvert seul sans segment d'initialisation (M8b, UI.MP4.FRAG.01) : la carte remplace la
  // vue Vidéo ; Ctrl+I (ou le bouton de la barre des vignettes) y ouvre le choix. La suggestion du
  // moteur n'est connue qu'à la fin de la passe : structure relue après l'indexation.
  const noInit = ready && root?.kind.type === "bmff" && root.kind.init_missing ? root.kind : null;
  const indexed = useApp((s) => s.index?.complete === true);
  const initSettled = indexed && tree.status === "ready";
  const [initAsk, setInitAsk] = useState(0);
  const askInit = (): void => {
    setChosenTab("video");
    setInitAsk((k) => k + 1);
  };
  const initAsked = useCallback((): void => setInitAsk(0), []);
  const preferred = defaultTabFor(source);
  const activeTab =
    tabs.find((tab) => tab.id === chosenTab && tab.available)?.id ??
    tabs.find((tab) => tab.id === preferred && tab.available)?.id ??
    tabs.find((tab) => tab.available)?.id ??
    null;

  useEffect(() => store.setState({ activeTab }), [store, activeTab]);

  const low = useLow();
  const hidden: PanelHidden = shownHidden(prefs.hidden, activeTab, { narrow, low });
  // Rapport déjà montré, puis replié par défaut (changement d'onglet, de taille) : gardé avec ses filtres,
  // son défilement et sa sélection. Replié par l'utilisateur, ou jamais montré : démonté, il ne lit rien.
  const [reportSeen, setReportSeen] = useState(false);
  if (!hidden.report && !reportSeen) setReportSeen(true);
  const reportKept = hidden.report && reportSeen && prefs.hidden?.report !== true;
  const viewRef = useRef<HTMLDivElement | null>(null);
  const reportRef = useRef<HTMLDivElement | null>(null);
  // Le focus que le rapport gardé avait passe à la vue.
  useLayoutEffect(() => {
    if (reportKept && reportRef.current?.contains(document.activeElement) === true) viewRef.current?.focus();
  }, [reportKept]);
  const layouts = layoutFor(shownLayout(prefs.layout, narrow), hidden);
  const hGroup = useGroupRef();
  const vGroup = useGroupRef();
  const navActions = useRef<NavActions | null>(null);

  // Disposition appliquée aux groupes quand les préférences ou les panneaux masqués changent.
  const { horizontal, vertical } = layouts;
  const [structureSize, dataSize, reportSize] = [horizontal.structure, horizontal.data, vertical.report];
  useEffect(() => {
    hGroup.current?.setLayout({
      structure: structureSize,
      center: 100 - structureSize - dataSize,
      data: dataSize,
    });
  }, [hGroup, structureSize, dataSize]);
  useEffect(() => {
    vGroup.current?.setLayout({ main: 100 - reportSize, report: reportSize });
  }, [vGroup, reportSize]);

  const togglePanel = (id: PanelId): void => {
    updatePrefs({ hidden: { ...prefs.hidden, [id]: !hidden[id] } });
  };
  const onUserLayout = (ids: PanelId[]) => (layout: Layout, meta: LayoutChangedMeta) => {
    if (!meta.isUserInteraction) return;
    const sizes: Partial<Record<PanelId, number>> = {};
    for (const id of ids) {
      const size = layout[id];
      if (size !== undefined) sizes[id] = size;
    }
    const { prefs: p } = store.getState();
    updatePrefs(afterUserResize(p.layout, p.hidden, hiddenNow(p.hidden, activeTab), chosenSizes(p.layout, sizes, narrow)));
  };

  // Export : l'état des vues (image courante, filtre, fenêtre) est lu au choix de l'entrée, jamais
  // suivi au rendu (un pas d'image ne lit rien de plus).
  const client = useClient();
  const hasCurrent = useApp((s) => s.current !== null);
  const transportBusy = useApp((s) => transportRunning(s.jobs));
  const [exporting, setExporting] = useState<{ session: SessionId; source: ExportSource } | null>(null);
  /** Dernier export choisi : la réponse d'un choix plus ancien est ignorée. */
  const exportAsked = useRef(0);
  const openExport = (choice: ExportChoice): void => {
    const s = store.getState();
    const session = s.sessionId;
    if (session === null) return;
    const asked = ++exportAsked.current;
    // Image, filtre et fenêtre figés maintenant : l'export est celui que le dialogue annonce.
    const cur = s.current;
    const tab = activeTab;
    const trPids = trFilterPids(s.trFilter, pidsOf(root).programs).pids;
    const bitrateWindowMs = s.bitrateWindowMs;
    const { video } = s.selection;
    const place = timingOf(s, session, video);
    const timing = video === null ? null : { video, audio: place.audio, window: place.window };
    const show = (frame: ViewExportContext["frame"]): void => {
      if (asked !== exportAsked.current) return;
      const view: ExportedView | null =
        choice === "structure"
          ? { type: "structure" }
          : choice === "frame"
            ? frame === null
              ? null
              : { type: "frame_data", video: frame.video, decode_idx: frame.decodeIdx }
            : viewToExport(tab, { frame, trPids, bitrateWindowMs, timing });
      if (view === null) return;
      const named = frame !== null && cur !== null && (view.type === "syntax_tree" || view.type === "frame_data");
      setExporting({ session, source: { kind: "view", view, ...(named ? { presIdx: cur.presIdx } : {}) } });
    };
    const needsFrame = choice === "frame" || (choice === "view" && tab === "syntax");
    if (!needsFrame || cur === null) {
      show(null);
      return;
    }
    // Dialogue ouvert tout de suite sur l'image choisie, en attente de son rang de décodage (une
    // lecture, au choix de l'export seulement) ; un échec y est dit.
    const type = choice === "frame" ? "frame_data" : "syntax_tree";
    const waiting = (problem: Failure | "missing" | null): void => {
      if (asked !== exportAsked.current) return;
      setExporting({ session, source: { kind: "frame", type, presIdx: cur.presIdx, problem } });
    };
    waiting(null);
    client.query("frames_window", { session, video: cur.video, mode: "all", pres_idx: cur.presIdx, count: 1 }).then(
      (w) => {
        const item = w.video === cur.video ? w.items.find((i) => i.pres_idx === cur.presIdx) : undefined;
        if (item === undefined) waiting("missing");
        else show({ video: cur.video, decodeIdx: item.decode_idx });
      },
      (e: unknown) => waiting(asFailure(e)),
    );
  };
  /** Dialogue fermé : une lecture encore en vol ne le rouvre pas. */
  const closeExport = (): void => {
    exportAsked.current++;
    setExporting(null);
  };
  const activeSpec = tabs.find((tab) => tab.id === activeTab);
  const viewName = activeSpec === undefined ? "" : t(activeSpec.labelId);
  const viewExportable = activeTab === "transport" || activeTab === "bitrate" || (activeTab === "syntax" && hasCurrent) || (activeTab === "timing" && selection.video !== null);
  const exportTip = t(!ready ? "tb-export-none-tip" : activeTab === "video" ? "tb-export-video-tip" : "tb-export-tip");
  const exportItems: MenuItem[] =
    !ready || activeTab === "video"
      ? []
      : [
          ...(viewExportable
            ? [
                {
                  id: "view",
                  label: t("export-menu-view", { view: viewName }),
                  tip: t("export-menu-view-tip", { view: viewName }),
                  run: () => openExport("view"),
                },
              ]
            : []),
          { id: "structure", label: t("export-menu-structure"), tip: t("export-menu-structure-tip"), run: () => openExport("structure") },
          ...(hasCurrent
            ? [{ id: "frame", label: t("export-menu-frame"), tip: t("export-menu-frame-tip"), run: () => openExport("frame") }]
            : []),
        ];

  const openSettings = (): void => settings.openSettings(sectionOfTab(activeTab));
  const shortcuts: Shortcut[] = [
    { keys: SETTINGS_SHORTCUT, run: openSettings },
    // Rapport replié : son export le montre d'abord. Déplié, le rapport a ce raccourci.
    { keys: EXPORT_SHORTCUT, enabled: () => ready && hidden.report, run: () => togglePanel("report") },
    { keys: INIT_SHORTCUT, enabled: () => noInit !== null, run: askInit },
    ...PANEL_IDS.map((id) => ({ keys: PANEL_SHORTCUTS[id], run: () => togglePanel(id) })),
    ...Array.from({ length: ALT_TABS }, (_, i) => ({
      keys: `Alt+${i + 1}`,
      run: () => {
        const tab = tabs[i];
        if (tab?.available === true) setChosenTab(tab.id);
      },
    })),
  ];
  useShortcuts(shortcuts);

  // Écran inerte sous tout dialogue modal (ouverture, réglages, export : convention `Dialog/modal`).
  const modal = useAnyModal();
  const file = session?.file ?? null;
  return (
    <div className={narrow ? "shell compact" : "shell"} data-testid="shell" data-dragging={flow.dragging ? "true" : undefined} inert={flow.modal || settings.open || modal}>
      <TitleBar
        compact={narrow}
        hidden={hidden}
        onTogglePanel={togglePanel}
        onOpen={() => flow.showOpenDialog()}
        onOpenUrl={() => flow.showUrlDialog()}
        onOpenRecent={(path) => flow.openRecent(path)}
        onCloseFile={() => flow.closeFile()}
        onDiagnostic={flow.exportDiagnostic}
        onSettings={openSettings}
        exportMenu={{ items: exportItems, tip: exportTip }}
        file={file === null ? null : { name: file.name, path: file.path }}
        opening={flow.opening}
        navigation={
          ready && selection.video !== null
            ? {
                goto: () => navActions.current?.focusGoto(),
                nextError: () => navActions.current?.nextIssue(),
                prevError: () => navActions.current?.prevIssue(),
              }
            : null
        }
      />
      <div className="shell-body">
        <Group
          orientation="vertical"
          groupRef={vGroup}
          defaultLayout={vertical}
          onLayoutChanged={onUserLayout(["report"])}
          className="shell-group"
        >
          <Panel id="main" className="shell-main">
            <div className="shell-row">
              {hidden.structure && <StructureRail query={structure} onShow={() => togglePanel("structure")} />}
              <Group
                orientation="horizontal"
                groupRef={hGroup}
                defaultLayout={horizontal}
                onLayoutChanged={onUserLayout(["structure", "data"])}
                className="shell-group"
                // Hauteur de la rangée (étirement), jamais le 100 % de la bibliothèque : WebKitGTK le
                // calculait sur le contenu le plus haut (panneau Données), si bien que la rangée passait
                // sous les vignettes et que la vidéo changeait de taille avec ce contenu.
                style={ROW_HEIGHT}
              >
                <Panel id="structure" className="shell-panel">
                  {!hidden.structure && (
                    <Region id="panel-structure" labelId="region-structure">
                      <StructureTree query={structure} onHide={() => togglePanel("structure")} />
                    </Region>
                  )}
                </Panel>
                <PanelSeparator />
                <Panel id="center" className="shell-panel">
                  <div className="center">
                    <div className="center-head">
                      <TabBar tabs={tabs} active={activeTab} onSelect={setChosenTab} leds={leds} />
                      <div className="center-spacer" />
                      {ready && <StreamHead root={root} hexUpper={hexUpper} />}
                    </div>
                    {/* Place réservée au bandeau (`.ab-slot`, rendue par lui) : son arrivée ou son retrait ne
                        décale pas la vue (un clic visé dans la vue ne tombe jamais à côté) ; aucune
                        place pour une source sans analyse (MP4). */}
                    {ready && <AnalysisBanner />}
                    <Tooltip content={t("region-view-tip")} hover={false}>
                      <div
                        ref={viewRef}
                        role="tabpanel"
                        id={activeTab === null ? undefined : `${tabDomId(activeTab)}-panel`}
                        aria-labelledby={activeTab === null ? undefined : tabDomId(activeTab)}
                        aria-label={activeTab === null ? t("region-view") : undefined}
                        data-testid="view"
                        data-tab={activeTab ?? ""}
                        className="view"
                        tabIndex={0}
                      >
                        {activeTab === "video" &&
                          (noInit === null ? (
                            <VideoView compact={narrow} />
                          ) : (
                            <FragmentInitPrompt
                              key={sessionId}
                              node={noInit}
                              settled={initSettled}
                              ask={initAsk}
                              onAsked={initAsked}
                              compact={narrow}
                            />
                          ))}
                        {activeTab === "syntax" && <SyntaxView compact={narrow} />}
                        {activeTab === "transport" && <TransportView root={root} compact={narrow} />}
                        {activeTab === "bitrate" && <BitrateView root={root} compact={narrow} />}
                        {activeTab === "timing" && <TimingView root={root} compact={narrow} />}
                        {activeTab === "segments" && <SegmentsView compact={narrow} root={root} />}
                        {activeTab === "boxes" && <BoxesView root={root} compact={narrow} />}
                        {activeTab === "manifest" && manifest !== null && <ManifestView manifest={manifest} compact={narrow} />}
                        {activeTab === "variants" && <VariantsSummary compact={narrow} live={manifest?.kind.type === "manifest" && manifest.kind.live} onAnalyze={() => setChosenTab("variants")} />}
                      </div>
                    </Tooltip>
                  </div>
                </Panel>
                <PanelSeparator />
                <Panel id="data" className="shell-panel">
                  {!hidden.data && (
                    <Region id="panel-data" labelId="region-data">
                      <DataPanel onHide={() => togglePanel("data")} manifest={manifest} analyzed={analyzedNode} />
                    </Region>
                  )}
                </Panel>
              </Group>
              {hidden.data && <Rail id="data" onShow={() => togglePanel("data")} />}
            </div>
            <Region id="thumbnails" labelId="region-thumbnails" className="thumbnails">
              <ThumbnailBar actionsRef={navActions} ott={analyzedNode !== null} {...(noInit === null ? {} : { onDesignateInit: askInit })} />
            </Region>
          </Panel>
          <PanelSeparator />
          <Panel id="report" className="shell-panel">
            {(!hidden.report || reportKept) && (
              <div ref={reportRef} className="report-slot">
                <Region id="panel-report" labelId="region-report" folded={reportKept}>
                  <ReportTable onHide={() => togglePanel("report")} ott={reportOtt} folded={reportKept} />
                </Region>
              </div>
            )}
          </Panel>
        </Group>
        {hidden.report && <Rail id="report" onShow={() => togglePanel("report")} />}
      </div>
      <StatusBar root={root} />
      {exporting !== null && (
        <ExportDialog
          session={exporting.session}
          source={exporting.source}
          running={transportBusy && exporting.session === sessionId && fedByTransport(exporting.source)}
          onClose={closeExport}
        />
      )}
    </div>
  );
}
