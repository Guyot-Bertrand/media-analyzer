// En-tête de la vue centrale (Main.dc.html) : flux sélectionné, son PID, son codec et profil, sa
// définition, son balayage et sa cadence (« 0x0100 · HEVC Main 10 · 3840 × 2160p50 »). Codec lu dans
// l'arbre du moteur (nœud du flux, ou racine d'un ES brut) ; profil, définition, balayage et cadence
// lus dans la séquence de la première image de la piste (`frame_data`, image 0), une lecture par
// piste, jamais à chaque image : tant qu'elle n'est pas lue (ou sans séquence connue), PID et codec
// seuls. Rien n'est déduit d'une absence : une partie inconnue est omise. Cadence d'un balayage
// entrelacé selon la convention EBU (« 1080i50 » : 50 trames/s) : `frame_rate` est en images/s
// (H.264 : time_scale / (2 × num_units_in_tick) ; MPEG-2 : frame_rate_code), donc doublée ; en HEVC
// elle est celle des images du VUI, qui sont des trames quand `field_seq_flag` vaut 1 : non doublée.
// Piste MP4 (M8b, `Main.dc.html`) : « track 1 » à la place du PID, codec de la séquence lue, sinon
// le type de l'entrée d'échantillon (`avc1`).
import type { InterpView, SeqInfoView, StructureNode } from "@contract";
import type { JSX } from "react";
import { formatPid } from "../../format/pid";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { formatTrimmed } from "../../i18n/format";
import { publishedOf } from "../../store/app";
import { useApp } from "../../store/context";
import { AUDIO_CODEC_NAMES, CODEC_SHORT_NAMES } from "../DataPanel/labels";
import { Tooltip } from "../Tooltip/Tooltip";

/** Nœud du flux `pid` dans l'arbre (piste MP4 : par son track_ID). */
function streamNode(node: StructureNode, pid: number): StructureNode | null {
  if (node.kind.type === "stream" && node.kind.pid === pid) return node;
  if (node.kind.type === "track" && node.kind.track_id === pid) return node;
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
  if (k?.type === "track") return k.codec;
  if (k?.type !== "stream") return null;
  if (k.codec !== null) return CODEC_SHORT_NAMES[k.codec];
  return k.kind.type === "audio" && k.kind.codec !== null ? AUDIO_CODEC_NAMES[k.kind.codec] : null;
}

/** Définition, balayage et cadence : « 1920 × 1080i50 ». Sans balayage connu, la définition seule. */
function sizeText(seq: SeqInfoView, t: ReturnType<typeof useT>, locale: "fr" | "en"): string {
  const size = t("stream-head-size", { width: String(seq.width), height: String(seq.height) });
  const letter = seq.scan === "progressive" ? "p" : seq.scan === "interlaced" ? "i" : null;
  if (letter === null) return size;
  const r = seq.frame_rate;
  if (r === null || r.den === 0) return `${size}${letter}`;
  const fps = r.num / r.den;
  const rate = letter === "i" && seq.codec !== "hevc" ? 2 * fps : fps;
  return `${size}${letter}${formatTrimmed(rate, locale)}`;
}

export function StreamHead({ root, hexUpper }: { root: StructureNode | null; hexUpper: boolean }): JSX.Element | null {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale() === "en" ? "en" : "fr";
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
  const track = root !== null && pid !== null && streamNode(root, pid)?.kind.type === "track";
  const show = video !== null ? seq : null;
  // Piste MP4 : codec de la séquence lue (nom court), sinon celui de l'arbre (type d'entrée).
  const codec = track && show !== null ? CODEC_SHORT_NAMES[show.codec] : codecOf(root, pid);
  const parts: { text: string; mono: boolean; normative: boolean }[] = [];
  if (pid !== null) parts.push({ text: track ? t("stream-head-track", { id: String(pid) }) : formatPid(pid, hexUpper), mono: true, normative: true });
  const profile = show?.profile ?? null;
  const interp = (v: InterpView): string => (v.type === "name" ? v.name : msg(v.message));
  const codecText = [codec, profile === null ? null : interp(profile)].filter((x) => x !== null && x !== "").join(" ");
  if (codecText !== "") parts.push({ text: codecText, mono: false, normative: true });
  if (show !== null) parts.push({ text: sizeText(show, t, locale), mono: false, normative: false });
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
