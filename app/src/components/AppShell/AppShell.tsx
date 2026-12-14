// Coque de l'écran principal (Main.dc.html, Portable.dc.html) : barre de titre et d'outils, arbre
// de structure à gauche, onglets et vue au centre, panneau Données à droite, vignettes puis rapport
// en bas, barre d'état (UI.LAYOUT.01). Panneaux redimensionnables par des séparateurs de 1 px et
// masquables (Ctrl+1/2/3, réduits à un rail), disposition gardée dans les préférences
// (UI.LAYOUT.02) ; repliés par défaut sur un écran étroit (UI.LAYOUT.03). Les vues des tâches
// suivantes se posent dans les emplacements (`data-testid` : panel-structure, view, panel-data,
// thumbnails, panel-report, statusbar).
import type { SessionId, StructureNode } from "@contract";
import { useEffect, useRef, useState, type JSX, type ReactNode } from "react";
import {
  Group,
  Panel,
  Separator,
  useGroupRef,
  type Layout,
  type LayoutChangedMeta,
} from "react-resizable-panels";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useShortcuts, type Shortcut } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import type { PanelHidden, UiPrefs } from "../../store/prefs";
import { AnalysisBanner } from "../AnalysisBanner/AnalysisBanner";
import { DataPanel } from "../DataPanel/DataPanel";
import { ErrorDialog } from "../ErrorDialog/ErrorDialog";
import { ALT_TABS, TabBar, tabDomId } from "../Tabs/Tabs";
import { tabsFor, type SelectionKind } from "../Tabs/tabs";
import { OPEN_SHORTCUT, PANEL_SHORTCUTS, TitleBar } from "../TitleBar/TitleBar";
import { Icon } from "../TitleBar/icons";
import { ReportTable } from "../ReportTable/ReportTable";
import { StructureRail, StructureTree } from "../StructureTree/StructureTree";
import { SyntaxView } from "../SyntaxView/SyntaxView";
import { TransportView } from "../TransportView/TransportView";
import { BitrateView } from "../BitrateView/BitrateView";
import { useStructure } from "../StructureTree/useStructure";
import { formatPid } from "../../format/pid";
import { ThumbnailBar, type NavActions } from "../ThumbnailBar/ThumbnailBar";
import { Tooltip } from "../Tooltip/Tooltip";
import { VideoView } from "../VideoView/VideoView";
import { NARROW_WIDTH, PANEL_IDS, afterUserResize, defaultHidden, layoutFor, type PanelId } from "./layout";
import "./AppShell.css";

/** Genre d'un flux de l'arbre, cherché par PID. */
function streamKind(node: StructureNode, pid: number): SelectionKind {
  const k = node.kind;
  if (k.type === "stream" && k.pid === pid) {
    if (k.kind.type === "video") return "video";
    return k.kind.type === "audio" ? "audio" : "data";
  }
  for (const child of node.children) {
    const found = streamKind(child, pid);
    if (found !== null) return found;
  }
  return null;
}

/** Largeur de la fenêtre, suivie. */
function useNarrow(): boolean {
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
  children,
}: {
  id: string;
  labelId: string;
  className?: string;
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
      >
        {children}
      </section>
    </Tooltip>
  );
}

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

/** Échec d'ouverture affiché par le dialogue. */
interface OpenFailure {
  error: EngineFailure | TransportFailure;
  path: string;
}

export function AppShell(): JSX.Element {
  const t = useT();
  const client = useClient();
  const store = useAppStore();
  const session = useApp((s) => s.session);
  const sessionId = useApp((s) => s.sessionId);
  const selection = useApp((s) => s.selection);
  const prefs = useApp((s) => s.prefs);
  const updatePrefs = (p: Partial<UiPrefs>): void => store.getState().updatePrefs(p);
  const narrow = useNarrow();
  const hidden: PanelHidden = prefs.hidden ?? defaultHidden(narrow);
  const layouts = layoutFor(prefs.layout, hidden);
  const hGroup = useGroupRef();
  const vGroup = useGroupRef();
  const pathField = useRef<HTMLInputElement>(null);
  const viewRef = useRef<HTMLDivElement>(null);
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
    updatePrefs({ hidden: { ...hidden, [id]: !hidden[id] } });
  };
  const onUserLayout = (ids: PanelId[]) => (layout: Layout, meta: LayoutChangedMeta) => {
    if (!meta.isUserInteraction) return;
    const sizes: Partial<Record<PanelId, number>> = {};
    for (const id of ids) {
      const size = layout[id];
      if (size !== undefined) sizes[id] = size;
    }
    const { prefs: p } = store.getState();
    updatePrefs(afterUserResize(p.layout, p.hidden ?? hidden, sizes));
  };

  // Arbre de structure : une lecture pour l'arbre, son rail et le genre du flux sélectionné.
  const ready = session?.state === "ready" && sessionId !== null;
  const structure = useStructure();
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
  const tabs = tabsFor({ kind });
  const [chosenTab, setChosenTab] = useState<string | null>(null);
  const activeTab =
    tabs.find((tab) => tab.id === chosenTab && tab.available)?.id ??
    tabs.find((tab) => tab.available)?.id ??
    null;

  // Ouverture par le champ du chemin ; échec de l'ouverture ou de la session ouverte : dialogue.
  const [opened, setOpened] = useState<{ id: SessionId; path: string } | null>(null);
  const [openFailure, setOpenFailure] = useState<OpenFailure | null>(null);
  const openPath = (raw: string): void => {
    const path = raw.trim();
    if (path === "") return;
    setOpenFailure(null);
    client.call("open", { path }).then(
      (id) => {
        setOpened({ id, path });
        // Ouverture lancée : focus sur la vue, pour que les raccourcis (inactifs dans le champ)
        // servent aussitôt.
        viewRef.current?.focus();
      },
      (e: unknown) => {
        if (e instanceof EngineFailure || e instanceof TransportFailure) {
          setOpenFailure({ error: e, path });
        } else {
          console.error("open failed", e);
          setOpenFailure({ error: new TransportFailure("other", String(e)), path });
        }
      },
    );
  };
  const sessionFailure: OpenFailure | null =
    opened !== null && session?.session === opened.id && session.state === "failed" && session.error !== null
      ? { error: new EngineFailure(session.error), path: opened.path }
      : null;
  const failure = openFailure ?? sessionFailure;
  // Focus rendu au champ du chemin une fois le dialogue fermé (la coque n'est plus inerte).
  const refocusPath = useRef(false);
  const closeFailure = (): void => {
    setOpenFailure(null);
    setOpened(null);
    refocusPath.current = true;
  };
  useEffect(() => {
    if (failure !== null || !refocusPath.current) return;
    refocusPath.current = false;
    pathField.current?.focus();
  }, [failure]);

  const shortcuts: Shortcut[] = [
    ...PANEL_IDS.map((id) => ({ keys: PANEL_SHORTCUTS[id], run: () => togglePanel(id) })),
    ...Array.from({ length: ALT_TABS }, (_, i) => ({
      keys: `Alt+${i + 1}`,
      run: () => {
        const tab = tabs[i];
        if (tab?.available === true) setChosenTab(tab.id);
      },
    })),
    { keys: OPEN_SHORTCUT, run: () => pathField.current?.focus() },
  ];
  useShortcuts(failure === null ? shortcuts : []);

  const file = session?.file ?? null;
  return (
    <div className={narrow ? "shell compact" : "shell"} data-testid="shell" inert={failure !== null}>
      <TitleBar
        compact={narrow}
        hidden={hidden}
        onTogglePanel={togglePanel}
        pathField={pathField}
        onOpenPath={openPath}
        file={file === null ? null : { name: file.name, path: file.path }}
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
                      <TabBar tabs={tabs} active={activeTab} onSelect={setChosenTab} />
                      <div className="center-spacer" />
                      {selection.pid !== null && (
                        <Tooltip content={t("stream-selected-tip")}>
                          <div className="center-stream" tabIndex={0}>
                            <span>{t("stream-selected")}</span>
                            <span className="mono">{formatPid(selection.pid, hexUpper)}</span>
                          </div>
                        </Tooltip>
                      )}
                    </div>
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
                        {activeTab === "video" && <VideoView compact={narrow} />}
                        {activeTab === "syntax" && <SyntaxView compact={narrow} />}
                        {activeTab === "transport" && <TransportView root={root} compact={narrow} />}
                        {activeTab === "bitrate" && <BitrateView root={root} compact={narrow} />}
                      </div>
                    </Tooltip>
                  </div>
                </Panel>
                <PanelSeparator />
                <Panel id="data" className="shell-panel">
                  {!hidden.data && (
                    <Region id="panel-data" labelId="region-data">
                      <DataPanel onHide={() => togglePanel("data")} />
                    </Region>
                  )}
                </Panel>
              </Group>
              {hidden.data && <Rail id="data" onShow={() => togglePanel("data")} />}
            </div>
            <Region id="thumbnails" labelId="region-thumbnails" className="thumbnails">
              <ThumbnailBar actionsRef={navActions} />
            </Region>
          </Panel>
          <PanelSeparator />
          <Panel id="report" className="shell-panel">
            {!hidden.report && (
              <Region id="panel-report" labelId="region-report">
                <ReportTable onHide={() => togglePanel("report")} />
              </Region>
            )}
          </Panel>
        </Group>
        {hidden.report && <Rail id="report" onShow={() => togglePanel("report")} />}
      </div>
      <footer className="statusbar" data-testid="statusbar" aria-label={t("region-status")} />
      <span data-testid="session" data-state={session?.state ?? "idle"} data-session={sessionId ?? ""} hidden />
      {failure !== null && (
        <ErrorDialog
          error={failure.error}
          path={failure.path}
          onClose={closeFailure}
          onChooseFile={closeFailure}
          onRetry={() => {
            closeFailure();
            void store.getState().reconnect();
          }}
        />
      )}
    </div>
  );
}
