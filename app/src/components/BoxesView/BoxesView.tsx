// Onglet Boîtes (BoxesView.dc.html, UI.BOX.01) : arbre des boîtes du fichier MP4 (non fragmenté,
// fMP4 local, fragment isolé) avec sa barre d'outils. Un fMP4 local de plus de 1 000 fragments
// montre ses groupes (Q4 · B) ; un fichier fragmenté accepte un instant dans « Aller à ». Une boîte
// demandée par le rapport (`boxTarget` de portée fichier) y est cherchée par son offset.
import type { StructureNode } from "@contract";
import { useCallback, useMemo, type JSX } from "react";
import { useApp, useAppStore } from "../../store/context";
import { bmffSource } from "../StructureTree/tree";
import { BoxTree } from "../BoxTree/BoxTree";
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
  const target = useApp((s) => (s.boxTarget !== null && s.boxTarget.scope.type === "file" ? s.boxTarget : null));
  const source = bmffSource(root);
  const trackVideo = useMemo(() => trackVideoOf(root), [root]);
  const served = useCallback(() => store.setState({ boxTarget: null }), [store]);
  const scope = useMemo(() => ({ type: "file" }) as const, []);
  if (session === null) return null;
  return (
    <div className="bxv">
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
      />
    </div>
  );
}
