// Segments reconstitués de la variante analysée (HLS.RECON.07), pour marquer « R » les messages du
// rapport qui les citent (`ReportRow.segment`) : rangs des lignes reconstituées du texte de sa
// playlist (`manifest_text`, en mémoire). Aucune lecture tant que l'arbre ne dit aucun segment
// reconstitué pour elle.
import type { StructureNode } from "@contract";
import { useMemo } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp } from "../../store/context";
import { useOttVersion } from "../SegmentsView/paged";

const NONE: ReadonlySet<number> = new Set();

export function useReconstructed(analyzed: StructureNode | null): ReadonlySet<number> {
  const session = useApp((s) => (s.session?.state === "ready" ? s.sessionId : null));
  const version = useOttVersion();
  const k = analyzed?.kind;
  const variant = k?.type === "variant" && (k.reconstructed ?? 0) > 0 ? k.variant : null;
  const q = useEngineQuery(
    "manifest_text",
    session === null || variant === null ? null : { session, playlist: { type: "variant", variant } },
    { version },
  );
  const text = variant === null ? null : valueOf(q);
  return useMemo(() => {
    if (text === null) return NONE;
    const out = new Set<number>();
    for (const l of text.lines) if (l.kind.type === "reconstructed") out.add(l.kind.segment);
    return out;
  }, [text]);
}
