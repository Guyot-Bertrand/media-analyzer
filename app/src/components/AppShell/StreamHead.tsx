// En-tête de la vue centrale (Main.dc.html) : flux sélectionné, son codec et sa définition à côté de
// son PID (« HEVC · 1280 × 720 · 0x0100 »). Codec lu dans l'arbre du moteur (nœud du flux, ou racine
// d'un ES brut) ; définition lue dans la séquence de la première image de la piste (`frame_data`,
// image 0), une lecture par piste, jamais à chaque image : tant qu'elle n'est pas lue (ou sans
// séquence connue), codec et PID seuls. Rien n'est déduit d'une absence : un codec inconnu n'est pas
// affiché.
import type { StructureNode } from "@contract";
import type { JSX } from "react";
import { formatPid } from "../../format/pid";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useT } from "../../i18n/I18nProvider";
import { publishedOf } from "../../store/app";
import { useApp } from "../../store/context";
import { AUDIO_CODEC_NAMES, CODEC_SHORT_NAMES } from "../DataPanel/labels";
import { Tooltip } from "../Tooltip/Tooltip";

/** Nœud du flux `pid` dans l'arbre. */
function streamNode(node: StructureNode, pid: number): StructureNode | null {
  if (node.kind.type === "stream" && node.kind.pid === pid) return node;
  for (const child of node.children) {
    const found = streamNode(child, pid);
    if (found !== null) return found;
  }
  return null;
}

/** Codec du flux sélectionné, tel que l'arbre le nomme ; `null` s'il ne le nomme pas. */
function codecOf(root: StructureNode | null, pid: number | null): string | null {
  if (root === null) return null;
  if (pid === null) return root.kind.type === "raw_es" ? CODEC_SHORT_NAMES[root.kind.codec] : null;
  const k = streamNode(root, pid)?.kind;
  if (k?.type !== "stream") return null;
  if (k.codec !== null) return CODEC_SHORT_NAMES[k.codec];
  return k.kind.type === "audio" && k.kind.codec !== null ? AUDIO_CODEC_NAMES[k.kind.codec] : null;
}

export function StreamHead({ root, hexUpper }: { root: StructureNode | null; hexUpper: boolean }): JSX.Element | null {
  const t = useT();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const pid = useApp((s) => s.selection.pid);
  const video = useApp((s) => s.selection.video);
  const published = useApp((s) => (publishedOf(s.published, s.selection.video) ?? 0) > 0);
  const q = useEngineQuery(
    "frame_data",
    ready && sessionId !== null && video !== null && published ? { session: sessionId, video, decode_idx: 0 } : null,
  );
  const seq = valueOf(q)?.sequence ?? null;
  if (pid === null && video === null) return null;
  const codec = codecOf(root, pid);
  const parts: { text: string; mono: boolean; normative: boolean }[] = [];
  if (codec !== null) parts.push({ text: codec, mono: false, normative: true });
  if (video !== null && seq !== null) {
    // Définition sans séparateur des milliers (« 1920 × 1080 »).
    parts.push({ text: t("stream-head-size", { width: String(seq.width), height: String(seq.height) }), mono: false, normative: false });
  }
  if (pid !== null) parts.push({ text: formatPid(pid, hexUpper), mono: true, normative: true });
  if (parts.length === 0) return null;
  return (
    <Tooltip content={t("stream-selected-tip")}>
      <div className="center-stream" tabIndex={0}>
        <span>{t("stream-selected")}</span>
        <span data-testid="stream-head">
          {parts.map((p, i) => (
            <span key={i}>
              {i > 0 && " · "}
              <span className={p.mono ? "mono" : undefined} translate={p.normative ? "no" : undefined}>
                {p.text}
              </span>
            </span>
          ))}
        </span>
      </div>
    </Tooltip>
  );
}
