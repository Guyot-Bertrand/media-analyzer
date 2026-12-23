// Onglet Boîtes (BoxesView.dc.html, UI.BOX.01) : bandeau repliable de la carte des octets (Q1 · A :
// G1, et G2 pour un MP4 non fragmenté hors largeur de portable) au-dessus de l'arbre des boîtes du
// fichier MP4 (non fragmenté, fMP4 local, fragment isolé) avec sa barre d'outils. Sélection partagée :
// un clic sur la carte montre la boîte dans l'arbre (même chemin que le rapport : `target` de
// `BoxTree`, qui attend les groupes), la boîte sélectionnée dans l'arbre donne son étage à la carte.
// `Alt+M` (focus dans la vue) replie la carte ; le choix est gardé dans les préférences. Un fMP4 local
// de plus de 1 000 fragments montre ses groupes (Q4 · B) ; un fichier fragmenté accepte un instant
// dans « Aller à ». Une boîte demandée par le rapport (`boxTarget` de portée fichier) y est cherchée
// par son offset.
import type { BoxView, StructureNode } from "@contract";
import { useCallback, useMemo, useRef, useState, type JSX } from "react";
import { useShortcuts } from "../../hooks/useShortcuts";
import { useApp, useAppStore } from "../../store/context";
import { bmffSource } from "../StructureTree/tree";
import { BoxMap, type MapSelection } from "../BoxMap/BoxMap";
import { BOX_SHORTCUTS, BoxTree, type BoxTreeTarget } from "../BoxTree/BoxTree";
import "./BoxesView.css";

/** Vidéo (identifiant des requêtes d'image) de la piste `trackId`, d'après l'arbre de structure. */
export function trackVideoOf(root: StructureNode | null): (trackId: number) => number | null {
  const map = new Map<number, number | null>();
  const walk = (n: StructureNode): void => {
    if (n.kind.type === "track") map.set(n.kind.track_id, n.kind.video);
    for (const c of n.children) walk(c);
  };
  if (root !== null) walk(root);
  return (id) => map.get(id) ?? null;
}

export function BoxesView({ root, compact = false }: { root: StructureNode | null; compact?: boolean }): JSX.Element | null {
  const store = useAppStore();
  const session = useApp((s) => s.sessionId);
  const name = useApp((s) => s.session?.file?.name ?? "");
  const folded = useApp((s) => s.prefs.boxMapFolded);
  const report = useApp((s) => (s.boxTarget !== null && s.boxTarget.scope.type === "file" ? s.boxTarget : null));
  const source = bmffSource(root);
  const trackVideo = useMemo(() => trackVideoOf(root), [root]);
  const scope = useMemo(() => ({ type: "file" }) as const, []);

  // Sélection partagée : boîte de l'arbre → étage de la carte ; clic sur la carte → boîte de l'arbre.
  const [selected, setSelected] = useState<MapSelection | null>(null);
  const onSelect = useCallback((b: BoxView | null) => setSelected(b === null ? null : { path: b.path, hasChildren: b.has_children }), []);
  const [picked, setPicked] = useState<{ path: number[]; nonce: number } | null>(null);
  const picks = useRef(0);
  const pick = useCallback((path: number[]) => setPicked({ path, nonce: ++picks.current }), []);
  const target: BoxTreeTarget | null = report ?? picked;
  const served = useCallback(
    (t: BoxTreeTarget) => {
      if ("path" in t) setPicked((cur) => (cur === t ? null : cur));
      else if (store.getState().boxTarget === t) store.setState({ boxTarget: null });
    },
    [store],
  );

  const fold = useCallback(() => store.getState().updatePrefs({ boxMapFolded: !store.getState().prefs.boxMapFolded }), [store]);
  const viewRef = useRef<HTMLDivElement | null>(null);
  useShortcuts([{ keys: BOX_SHORTCUTS.map, run: fold }], viewRef);

  if (session === null) return null;
  return (
    <div ref={viewRef} className="bxv">
      <BoxMap
        key={`map-${session}`}
        session={session}
        scope={scope}
        name={name}
        compact={compact}
        interleave={source === "mp4"}
        selected={selected}
        onPick={pick}
        folded={folded}
        onFold={fold}
      />
      <BoxTree
        key={session}
        testId="boxes-view"
        session={session}
        scope={scope}
        rootLabel={name}
        compact={compact}
        grouped={source === "fmp4"}
        fragmented={source === "fmp4" || source === "fragment"}
        trackVideo={trackVideo}
        firstFrame={source === "fragment" ? 0 : null}
        target={target}
        onTargetServed={served}
        onSelect={onSelect}
      />
    </div>
  );
}
