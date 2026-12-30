// Arbre de structure (StructureTree.dc.html) : Transport Stream, tables PSI/SI, programmes et
// flux élémentaires avec leur PID en hexadécimal et en décimal (STRUCT.TREE.01, casse du réglage
// `ui.hex_uppercase`, SET.DISPLAY.01), badge du porteur du PCR (STRUCT.TREE.02), flux non analysés
// grisés (STRUCT.TREE.04), LED de l'état agrégé du moteur (STRUCT.TREE.07) ; un seul arrêt de
// tabulation (`aria-activedescendant`). Replié, le panneau devient un rail d'icônes des flux dont un
// clic sélectionne le flux (STRUCT.TREE.08). La sélection d'un flux passe par le store
// (`selectStream`) ; la première vidéo est choisie par le store à l'ouverture (STRUCT.TREE.06).
// Contenu OTT (UI.OTT.TREE.01) : manifeste, variantes (« 1080p · 6 Mb/s · avc1.640028 », durées listée
// et reconstituée, cadenas du contenu chiffré HLS.ENC.01, « Analyser cette variante ») et rendus ;
// aucun nœud par segment. Les URL sont montrées entières, identifiants compris (diagnostic).
// MPD (UI.DASH.TREE.01, `dash.ts`) : Period, AdaptationSet, Representation et EventStream nommés
// comme dans la norme ; Period repliées après la première.
// MP4 (UI.MP4.TREE.01) : racine `bmff`, `moov` ou segment d'initialisation d'une variante, pistes
// « 1 · vidéo · avc1 · und » (track_ID dans la colonne d'identifiant, cadenas d'une piste chiffrée,
// compteurs des messages) ; aucun nœud par fragment.
import type { InterpView, PassState, RatioView, StructureNode, UnjudgedRule } from "@contract";
import { Fragment, useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { asFailure } from "../../api/errors";
import { formatHex, formatPid } from "../../format/pid";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { formatDecimal, formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { publishedOf, type ChosenRep } from "../../store/app";
import { analysisPending, cancellable, manifestSession, pendingAction, pendingRendition, pendingVariant, waitingRequest, type VariantTarget } from "../../store/app";
import { useApp, useAppStore } from "../../store/context";
import { AUDIO_CODEC_NAMES, CODEC_NAMES } from "../DataPanel/labels";
import { EmptyState, LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { NBSP } from "../SegmentsView/format";
import type { ManifestRef } from "@contract";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";
import { type CheckView, checkOfJob, gapsOf, isJudged, noCountsId, uncountedFault } from "../VideoSheet/check";
import { useSheetState } from "../VideoSheet/SheetProvider";
import type { SheetState } from "../VideoSheet/useVideoSheet";
import { gapsText } from "../VideoSheet/why";
import { PANEL_SHORTCUTS } from "../TitleBar/TitleBar";
import {
  dashCounts,
  dashCountsLabel,
  dashId,
  dashInfo,
  eventStreamLabel,
  foldedPeriods,
  isDash,
  isProtected,
  mpdType,
  periodLabel,
  repLabel,
  setLabel,
} from "./dash";
import {
  LIVE_PATH,
  LOCK_PATH,
  NULL_PID,
  TREE_ICONS,
  analyzedOf,
  clockLabel,
  durationLabel,
  isMp4Node,
  isNotAnalysed,
  isTts,
  rowLed,
  streamRows,
  treeCounts,
  treeRows,
  variantLabel,
  type TreeIcon,
  type TreeRow,
} from "./tree";
import { TtsNotice } from "./TtsNotice";
import type { StructureQuery } from "./useStructure";
import "./StructureTree.css";

type T = ReturnType<typeof useT>;

/** Noms courts des codecs vidéo dans l'arbre (normatifs, jamais traduits). */
const VIDEO_SHORT: Record<keyof typeof CODEC_NAMES, string> = { hevc: "HEVC", h264: "H.264", mpeg2: "MPEG-2" };

function TreeIconSvg({ icon, size = 15 }: { icon: TreeIcon; size?: number }): JSX.Element {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="st-icon"
    >
      <path d={TREE_ICONS[icon]} />
    </svg>
  );
}

/** Nature générique d'un flux (STRUCT.TREE.04) : Vidéo, Audio, Sous-titres, Télétexte, SCTE-35, Données. */
function kindName(node: StructureNode, t: T): string {
  const k = node.kind;
  if (k.type !== "stream") return "";
  switch (k.kind.type) {
    case "video":
      return t("tree-kind-video");
    case "audio":
      return t("tree-kind-audio");
    case "subtitles":
      return t("tree-kind-subtitles");
    case "teletext":
      return t("tree-kind-teletext");
    case "scte35":
      return "SCTE-35";
    case "data":
      return t("tree-kind-data");
  }
}

/** Forme d'un MP4 dans le libellé de la racine (noms normatifs). */
const BMFF_FORM = { mp4: "MP4", mov: "MOV", fragmented: "fMP4" } as const;

/** Format d'un manifeste dans le libellé de la racine (noms normatifs). */
const MANIFEST_FORMAT = { hls: "HLS", dash: "DASH" } as const;

/** Libellé d'une ligne. */
export function rowLabel(row: TreeRow, t: T, fileName: string | null, l: "fr" | "en" = "fr"): string {
  const node = row.node;
  if (node === null) return t("tree-pcr-row");
  const k = node.kind;
  switch (k.type) {
    case "transport_stream":
      return "Transport Stream";
    case "pat":
      return "PAT";
    case "cat":
      return "CAT";
    case "sdt":
      return "SDT";
    case "program":
      return k.service_name === null
        ? t("tree-program", { number: k.program })
        : t("tree-program-service", { number: k.program, service: k.service_name });
    case "raw_es":
      return t("tree-raw-es", { codec: VIDEO_SHORT[k.codec] });
    case "other":
      return fileName ?? k.name;
    // Contenu OTT (M8a) : nom tel que rendu par le moteur (identifiants d'URL compris).
    case "manifest":
      return fileName === null ? t("tree-manifest") : t("tree-manifest-named", { format: MANIFEST_FORMAT[k.format], name: fileName });
    // MPD (M8d) : éléments nommés comme dans la norme.
    case "period":
      return periodLabel(k);
    case "adaptation_set":
      return setLabel(k, t);
    case "dash_representation":
      return repLabel(k, l);
    case "event_stream":
      return eventStreamLabel(k.stream, k.scheme);
    case "variant":
      if (k.dash != null) return repLabel({ rep_id: k.dash.rep_id, bandwidth: k.bandwidth }, l);
      return variantLabel(k, l) ?? t("tree-variant", { number: k.variant });
    case "rendition": {
      if (k.dash != null) return repLabel(k.dash, l);
      const kind = t(`tree-rendition-${k.kind}`);
      const head = k.language === null ? kind : t("tree-rendition-lang", { kind, language: k.language });
      return `${head} · ${k.name}`;
    }
    // MP4 (M8b) : forme et nom du fichier, noms normatifs, segment d'initialisation par son URL,
    // piste « track_ID · nature · codec · langue » (ce que le fichier ne dit pas est omis).
    case "bmff": {
      const name = fileName ?? "ISO BMFF";
      return k.kind === "fragment" ? t("tree-bmff-fragment", { name }) : `${BMFF_FORM[k.kind]} · ${name}`;
    }
    case "movie":
      return "moov";
    case "init_segment":
      return k.uri;
    case "track":
      return [String(k.track_id), t(`tree-track-kind-${k.kind.type}`), k.codec ?? k.handler, k.language]
        .filter((x): x is string => x !== null && x !== "")
        .join(" · ");
    case "stream": {
      // Transport seul (dit par le moteur) : libellé générique, mention sur la ligne d'information.
      if (isNotAnalysed(node)) return kindName(node, t);
      if (k.kind.type === "video" && k.codec !== null) return t("tree-stream-video", { codec: VIDEO_SHORT[k.codec] });
      if (k.kind.type === "audio" && k.kind.codec !== null) {
        // Le nom normatif « MPEG audio » dit déjà « audio » : libellé à part (pas de doublon).
        if (k.kind.codec === "mpeg_audio") return t("tree-stream-audio-mpeg");
        return t("tree-stream-audio", { codec: AUDIO_CODEC_NAMES[k.kind.codec] });
      }
      return kindName(node, t);
    }
  }
}

/**
 * Libellé non traduisible (`translate="no"`) : nom normatif d'une table ou du conteneur, ou nom
 * du fichier.
 */
export function rawLabel(row: TreeRow): boolean {
  const type = row.node?.kind.type;
  return (
    type === "transport_stream" ||
    type === "pat" ||
    type === "cat" ||
    type === "sdt" ||
    type === "other" ||
    type === "manifest" ||
    type === "period" ||
    type === "dash_representation" ||
    type === "event_stream" ||
    type === "variant" ||
    type === "rendition" ||
    type === "movie" ||
    type === "init_segment"
  );
}

/** Vidéos sous un nœud, lui compris ; `null` : flux vidéo que le moteur n'indexe pas, donc ne contrôle pas. */
function videosUnder(node: StructureNode): (number | null)[] {
  const k = node.kind;
  const below = node.children.flatMap(videosUnder);
  if (k.type === "raw_es") return [k.video, ...below];
  if (k.type !== "stream" && k.type !== "track") return below;
  const video = k.type === "stream" && k.analysis !== "indexed" ? null : k.video;
  return video === null && k.kind.type !== "video" ? below : [video, ...below];
}

/** Vidéo d'un nœud sans jugement connu : sa LED à la place du vert, et ce qui en est dit. */
type Unchecked = { led: LedState; text: string } | null;

type Mark = { led: LedState; id: string } | { led: LedState; said: string };

const UNCHECKED = {
  off: { led: "off", id: "status-conformance-off" },
  waiting: { led: "run", id: "status-conformance-waiting" },
  running: { led: "run", id: "status-conformance-running" },
  cancelled: { led: "off", id: "status-conformance-cancelled" },
  failed: { led: "off", id: "status-conformance-failed" },
} as const satisfies Record<Exclude<PassState["type"], "done">, Mark>;

/** Contrôle fini, mais des règles n'ont pas pu juger : leur nombre et la raison ; `null` : tout l'a été. */
function gapsMark(gaps: readonly UnjudgedRule[], t: T): Mark | null {
  const said = gapsText(gaps, t);
  return said === null ? null : { led: "info", said };
}

/** Vidéo courante : sa fiche dit si le contrôle l'a jugée ; `null` : oui. */
function currentMark(s: SheetState, job: CheckView, t: T): Mark | null {
  if (s.latest !== null) {
    const { pass } = s.latest;
    if (pass.type !== "done") return UNCHECKED[pass.type];
    if (isJudged(s.latest)) return null;
    const id = noCountsId(s.latest) ?? (uncountedFault(s.latest) === null ? null : "status-conformance-syntax");
    return id === null ? gapsMark(gapsOf(s.latest), t) : { led: "off", id };
  }
  if (job.pass.type !== "done") return UNCHECKED[job.pass.type];
  if (s.error !== null) return { led: "off", id: "status-conformance-unread" };
  if (s.sequences?.length === 0 && s.sequencesFinal) return { led: "off", id: "status-conformance-no-params" };
  return { led: "run", id: "tree-check-reading" };
}

/**
 * Autre vidéo : l'état de son contrôle, rendu par le moteur (`checks`) ; `null` : jugée en entier. Sans lui, seul
 * l'avancement de la tâche est connu, jamais si elle a jugé quelque chose. Une passe de syntaxe seule est la
 * même tâche : la fiche courante la dit (`off`).
 */
function otherMark(s: SheetState, video: number, job: CheckView, t: T): Mark | null {
  const own = s.checks?.find((c) => c.video === video);
  if (own !== undefined && (own.pass.type !== "done" || own.unjudged != null)) {
    return own.pass.type === "done" ? gapsMark(own.unjudged ?? [], t) : UNCHECKED[own.pass.type];
  }
  const { pass } = s.latest?.pass.type === "off" ? s.latest : job;
  return pass.type === "done" ? { led: "off", id: "tree-check-other" } : UNCHECKED[pass.type];
}

/** Le vert du moteur dit « aucun message » : sur une vidéo, il se lirait « conforme ». Jamais de vert sans jugement. */
function useUnchecked(): (row: TreeRow) => Unchecked {
  const t = useT();
  const s = useSheetState();
  const settings = useApp((x) => x.settings);
  const job = useApp((x) => syntaxJob(x.jobs));
  return (row) => {
    if (s === null || s.session === null || row.node?.state !== "ok") return null;
    const check = checkOfJob(job, settings);
    const marks = videosUnder(row.node)
      .map((v) => (v === null ? UNCHECKED.off : v === s.video ? currentMark(s, check, t) : otherMark(s, v, check, t)))
      .filter((m) => m !== null);
    const worst = marks.find((m) => m.led === "off") ?? marks.find((m) => m.led === "info") ?? marks[0];
    return worst === undefined ? null : { led: worst.led, text: t("status-conformance", { state: "said" in worst ? worst.said : t(worst.id) }) };
  };
}

/** Résumé des messages d'un nœud (infobulle). */
function stateSummary(node: StructureNode, t: T, n: (v: number) => string, unchecked: Unchecked): string {
  const parts: string[] = [];
  if (node.errors > 0) parts.push(t("tree-tip-errors", { n: node.errors, count: n(node.errors) }));
  if (node.warnings > 0) parts.push(t("tree-tip-warnings", { n: node.warnings, count: n(node.warnings) }));
  if (parts.length > 0) return parts.join(" · ");
  // État en défaut sans message compté : un indicateur TR 101 290.
  if (node.state === "error" || node.state === "warning") return t("tree-tip-indicator");
  if (node.state === "pending") return t("tree-tip-pending");
  if (node.state === "partial") return t("tree-tip-partial");
  return unchecked === null ? t("tree-tip-ok") : `${t("tree-tip-ok")} · ${unchecked.text}`;
}

/** Action de l'utilisateur sur une variante : en attente de la reconstitution, ou refusée. */
export type VariantAction = "pending" | { failed: string } | null;

/** Libellé et information entiers d'un nœud d'un MPD, en tête de son infobulle (la ligne les coupe). */
function dashLead(row: TreeRow, live: boolean, t: T, l: "fr" | "en"): string | null {
  const info = row.node === null ? null : dashInfo(row.node, live, t, l);
  return info === null ? null : [rowLabel(row, t, null, l), info].filter((x) => x !== "").join(" · ");
}

/** Infobulle d'une ligne (une seule, qui dit aussi ce que signale le badge PCR). */
function rowTip(
  row: TreeRow,
  t: T,
  n: (v: number) => string,
  action: VariantAction = null,
  reconstructing = false,
  unchecked: Unchecked = null,
): string {
  const node = row.node;
  if (node === null) return t("tree-pcr-row-tip");
  const k = node.kind;
  const summary = stateSummary(node, t, n, unchecked);
  let tip = summary;
  if (row.notAnalysed) tip = `${t("tree-tip-na")} — ${summary}`;
  else if (node.children.length > 0) tip = t("tree-tip-agg", { summary });
  if (k.type === "rendition" && k.dash == null && k.error != null) tip = t("tree-rendition-error-tip", { reason: k.error });
  if (k.type === "variant" || (k.type === "rendition" && k.dash != null)) {
    const rep = k.dash != null;
    if (k.error != null) tip = t(rep ? "tree-dash-error" : "tree-variant-error-tip", { reason: k.error });
    if (action === "pending") {
      const waiting = reconstructing ? "tree-reconstruct-pending-tip" : rep ? "tree-dash-pending-tip" : "tree-variant-pending-tip";
      tip = `${t(waiting)} — ${tip}`;
    } else if (action !== null) tip = `${t(rep ? "tree-variant-failed" : "tree-variant-failed-tip", { reason: action.failed })} — ${tip}`;
    else if (k.analyzed) tip = `${t(rep ? "tree-dash-analyzed-tip" : "tree-variant-analyzed-tip")} — ${tip}`;
  }
  if (isProtected(node) || (k.type === "manifest" && k.format === "dash" && k.encrypted) || (k.type === "variant" && k.dash != null && k.encrypted))
    return `${tip} — ${t("tree-dash-protected-tip")}`;
  if ((k.type === "manifest" || k.type === "variant" || k.type === "track") && k.encrypted) tip = `${tip} — ${t("tree-encrypted-tip")}`;
  if (!row.pcr) return tip;
  return `${tip} — ${t(row.pcrPlace?.type === "pmt" ? "tree-pcr-pmt-tip" : "tree-pcr-tip")}`;
}

/** État d'une icône du rail : résumé des messages, comme l'arbre (et la mention « non analysé »). */
function railState(row: TreeRow, t: T, n: (v: number) => string, unchecked: Unchecked): string {
  const node = row.node;
  if (node === null) return t("tree-pcr-row-tip");
  const summary = stateSummary(node, t, n, unchecked);
  return row.notAnalysed ? `${summary} · ${t("tree-not-analysed")}` : summary;
}

/** Images par seconde d'un rapport : entier, sinon deux décimales. */
function rateLabel(r: RatioView, l: "fr" | "en"): string {
  const v = r.num / r.den;
  return Number.isInteger(v) ? formatInt(v, l) : formatDecimal(v, 2, l);
}

/**
 * Définition, fréquence d'images et profil d'une piste vidéo (STRUCT.TREE.01), lus dans la séquence
 * de sa première image (`frame_data`) dès qu'elle est publiée ; lecture en cours ou en échec dite.
 */
function VideoInfo({ video }: { video: number }): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const publishedList = useApp((s) => s.published);
  const published = (publishedOf(publishedList, video) ?? 0) > 0;
  const q = useEngineQuery(
    "frame_data",
    ready && sessionId !== null && published ? { session: sessionId, video, decode_idx: 0 } : null,
  );
  const value = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  const seq = value?.sequence ?? null;
  if (seq !== null) {
    const interp = (v: InterpView): string => (v.type === "name" ? v.name : msg(v.message));
    // Définition sans séparateur des milliers (« 1920 × 1080 »).
    const args = { width: String(seq.width), height: String(seq.height), profile: interp(seq.profile) };
    return (
      <span data-testid="tree-video-info">
        {seq.frame_rate === null
          ? t("tree-video-info-no-rate", args)
          : t("tree-video-info", { ...args, fps: rateLabel(seq.frame_rate, l) })}
      </span>
    );
  }
  if (q.status === "error") {
    return (
      <Tooltip content={t("tree-video-failed-tip", { reason: failureText(q.error).message })}>
        <span data-testid="tree-video-info" data-failed="true">
          {t("tree-video-failed")}
        </span>
      </Tooltip>
    );
  }
  if (q.status === "ready") {
    // Image sans séquence connue : rien d'inventé.
    return <span data-testid="tree-video-info">{t("tree-video-failed")}</span>;
  }
  return <span data-testid="tree-video-info">{t("tree-video-loading")}</span>;
}

/** Ligne d'information sous le libellé (`programs` : programmes de l'arbre, pour la PAT). */
function RowInfo({
  row,
  live,
  programs,
  t,
  l,
  action,
}: {
  row: TreeRow;
  /** Manifeste en direct. */
  live: boolean;
  programs: number;
  t: T;
  l: "fr" | "en";
  action: VariantAction;
}): JSX.Element | null {
  const node = row.node;
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const index = useApp((s) => s.index);
  const reconstructing = useApp((s) => pendingAction(s) === "reconstruct");
  if (node === null) return <>{t("tree-pcr-row-info")}</>;
  const k = node.kind;
  const n = (v: number): string => formatInt(v, l);
  switch (k.type) {
    case "transport_stream": {
      if (index !== null && !index.complete && !index.cancelled && index.bytes_total > 0) {
        const percent = Math.floor((index.bytes_done / index.bytes_total) * 100);
        return <>{t("tree-indexing", { percent: n(percent) })}</>;
      }
      const size = n(k.packet_size);
      return <>{k.ts_id === null ? t("tree-ts-info-no-id", { size }) : t("tree-ts-info", { tsid: n(k.ts_id), size })}</>;
    }
    case "pat":
      return <>{t("tree-pat-info", { n: programs, count: n(programs) })}</>;
    case "program": {
      const count = node.children.length;
      const streams = t("tree-footer-streams", { n: count, count: n(count) });
      return (
        <>
          {k.pcr_pid === null || k.pcr_pid === NULL_PID
            ? t("tree-program-info-no-pcr", { streams })
            : row.pcrPlace?.type === "other_program"
              ? t("tree-program-info-shared", {
                  pcr: formatPid(k.pcr_pid, upper),
                  program: row.pcrPlace.program,
                  streams,
                })
              : t("tree-program-info", { pcr: formatPid(k.pcr_pid, upper), streams })}
          {k.provider !== null && k.provider !== "" && <span translate="no">{` · ${k.provider}`}</span>}
        </>
      );
    }
    case "stream": {
      const st = `stream_type ${formatHex(k.stream_type, 2, upper)}`;
      if (k.analysis === "indexed" && k.video !== null) {
        return (
          <>
            <VideoInfo video={k.video} />
            <span translate="no">{` · ${st}`}</span>
          </>
        );
      }
      if (k.analysis === "transport") {
        // Codec reconnu dans la PMT (s'il l'est), puis la mention du moteur.
        const codec = k.kind.type === "audio" && k.kind.codec !== null ? AUDIO_CODEC_NAMES[k.kind.codec] : null;
        return <>{[codec, t("tree-not-analysed"), st].filter((x) => x !== null).join(" · ")}</>;
      }
      return <span translate="no">{st}</span>;
    }
    case "raw_es":
      return <VideoInfo video={k.video} />;
    case "manifest": {
      if (k.format === "dash") {
        const periods = k.periods == null ? "" : ` · ${t("tree-dash-periods", { n: k.periods, count: n(k.periods) })}`;
        return <>{`type="${mpdType(k.live)}"${periods}`}</>;
      }
      const count = node.children.filter((c) => c.kind.type === "variant").length;
      const variants = t("tree-footer-variants", { n: count, count: n(count) });
      return <>{k.live ? `${variants} · ${t("tree-live")}` : variants}</>;
    }
    case "period": {
      const text = dashInfo(node, live, t, l) ?? "";
      return <>{row.hasChildren && !row.expanded ? `${text} · ${t("tree-dash-folded")}` : text}</>;
    }
    case "adaptation_set":
    case "dash_representation":
    case "event_stream":
      return <>{dashInfo(node, live, t, l)}</>;
    case "variant":
    case "rendition": {
      // Playlist ou Representation injoignable : dite de même pour une variante et un rendu.
      const unreachable =
        k.error == null ? null : (
          <span className="st-error" data-testid="tree-variant-state" data-state="error">
            {t(k.dash != null ? "tree-dash-error" : "tree-variant-error", { reason: k.error })}
          </span>
        );
      if (k.type === "rendition" && unreachable !== null && action === null) return unreachable;
      if (k.type === "rendition" && k.dash == null)
        // Rendu audio analysé : le contenu audio est l'objet de M9.
        return k.analyzed && k.kind === "audio" ? (
          <span data-testid="tree-m9">{t("tree-rendition-m9")}</span>
        ) : (
          <span translate="no">{k.language ?? ""}</span>
        );
      if (action === "pending")
        return (
          <span data-testid="tree-variant-state" data-state="pending">
            {t(reconstructing ? "tree-reconstruct-pending" : "tree-variant-pending")}
          </span>
        );
      if (action !== null)
        return (
          <span className="st-error" data-testid="tree-variant-state" data-state="failed">
            {t("tree-variant-failed", { reason: action.failed })}
          </span>
        );
      if (k.type === "rendition") {
        const segments = dashInfo(node, live, t, l);
        return (
          <>
            {segments}
            {k.kind === "audio" && (
              <span data-testid="tree-m9">{`${segments === null ? "" : " · "}${t("tree-rendition-m9")}`}</span>
            )}
          </>
        );
      }
      if (unreachable !== null) return unreachable;
      // Durées listée et reconstituée (HLS.RECON.07) : la reconstituée seulement une fois mesurée,
      // sinon le nombre de segments reconstitués (jamais une estimation).
      const dur = (s: number): string => durationLabel(s).text.replace(/ /g, NBSP);
      const recon = k.reconstructed ?? 0;
      if (k.dash != null) return <>{dashInfo(node, live, t, l)}</>;
      if (k.listed_s !== null) {
        const listed = dur(k.listed_s);
        if (k.reconstructed_s !== null) return <>{t("tree-variant-listed-reconstructed", { listed, reconstructed: dur(k.reconstructed_s) })}</>;
        if (recon > 0) return <>{t("tree-variant-listed-reconstructed-count", { listed, n: recon, count: n(recon) })}</>;
        return <>{t("tree-variant-listed", { listed })}</>;
      }
      if (k.reconstructed_s !== null) return <>{t("tree-variant-reconstructed", { reconstructed: dur(k.reconstructed_s) })}</>;
      if (recon > 0) return <>{t("tree-segments-reconstructed", { n: recon, count: n(recon) })}</>;
      return null;
    }
    case "bmff": {
      if (k.init_missing) return <>{t("tree-bmff-no-init")}</>;
      const brands = [k.major_brand, ...k.compatible].filter((b, i, all): b is string => b !== null && all.indexOf(b) === i);
      const parts = ["ISO BMFF"];
      if (brands.length > 0) parts.push(brands.join(", "));
      if (k.cmaf) parts.push("CMAF");
      if (k.fragments !== null) parts.push(t("tree-bmff-fragments", { n: k.fragments, count: n(k.fragments) }));
      return <>{parts.join(" · ")}</>;
    }
    case "movie": {
      const count = node.children.length;
      const tracks = t("tree-footer-tracks", { n: count, count: n(count) });
      return <>{k.duration_s === null ? tracks : t("tree-bmff-movie-info", { tracks, duration: clockLabel(k.duration_s) })}</>;
    }
    case "init_segment": {
      const count = node.children.length;
      return <>{t("tree-footer-tracks", { n: count, count: n(count) })}</>;
    }
    case "track": {
      const samples = t("tree-track-samples", { n: k.samples, count: n(k.samples) });
      const tail = k.duration_s === null ? samples : `${samples} · ${clockLabel(k.duration_s)}`;
      // Piste vidéo indexée : définition, fréquence et profil, comme un flux du TS.
      if (k.video !== null) {
        return (
          <>
            <VideoInfo video={k.video} />
            {` · ${tail}`}
          </>
        );
      }
      return <>{tail}</>;
    }
    default:
      return null;
  }
}

/** Ligne de l'arbre. */
function Row({
  row,
  dash,
  live,
  programs,
  domId,
  active,
  describedBy,
  selected,
  action,
  unchecked,
  onPick,
  onToggle,
}: {
  row: TreeRow;
  /** Ligne d'un MPD. */
  dash: boolean;
  live: boolean;
  programs: number;
  domId: string;
  active: boolean;
  /** Région qui décrit la ligne active (messages, état), liée par `aria-describedby`. */
  describedBy: string | undefined;
  selected: boolean;
  /** Action en cours ou refusée sur cette variante. */
  action: VariantAction;
  unchecked: Unchecked;
  onPick: () => void;
  onToggle: () => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const fileName = useApp((s) => s.session?.file?.name ?? null);
  const reconstructing = useApp((s) => pendingAction(s) === "reconstruct");
  const node = row.node;
  const kind = node?.kind;
  // Attente de la reconstitution : « en cours », jamais « analysée ».
  const own = rowLed(row);
  const led = action === "pending" ? "run" : action !== null ? "err" : own === "ok" ? (unchecked?.led ?? own) : own;
  const encrypted =
    ((kind?.type === "manifest" || kind?.type === "variant" || kind?.type === "track") && kind.encrypted) ||
    (node !== null && isProtected(node));
  // MPD : « protégé » (ContentProtection) ; une piste garde les mots du conteneur.
  const lockIds =
    dash && kind?.type !== "track" ? ({ name: "tree-dash-protected", tip: "tree-dash-protected-tip" } as const) : ({ name: "tree-encrypted", tip: "tree-encrypted-tip" } as const);
  const nodeId = node === null ? null : dashId(node);
  // Compteurs des messages d'un nœud MP4 ou d'un MPD (StructureTree.dc.html : « 2 ● 1 ▲ »).
  const counts =
    node === null || !(dash || isMp4Node(node))
      ? []
      : [node.errors > 0 ? `${n(node.errors)} ●` : null, node.warnings > 0 ? `${n(node.warnings)} ▲` : null].filter(
          (x): x is string => x !== null,
        );
  const analyzed = (kind?.type === "variant" || kind?.type === "rendition") && kind.analyzed;
  const lead = dashLead(row, live, t, l);
  const tip = rowTip(row, t, n, action, reconstructing, unchecked);
  const classes = dash ? ["st-row", "st-dash"] : ["st-row"];
  if (active) classes.push("st-active");
  if (selected) classes.push("st-selected");
  if (row.notAnalysed) classes.push("st-na");
  if (row.depth < 2 && row.hasChildren) classes.push("st-strong");
  if (analyzed) classes.push("st-analyzed");
  return (
    <Tooltip content={lead === null ? tip : `${lead} — ${tip}`}>
      <div
        id={domId}
        role="treeitem"
        aria-level={row.depth + 1}
        aria-expanded={row.hasChildren ? row.expanded : undefined}
        aria-selected={selected}
        aria-current={analyzed ? "true" : undefined}
        aria-busy={action === "pending" ? true : undefined}
        aria-describedby={describedBy}
        className={classes.join(" ")}
        style={{ paddingLeft: 8 + row.depth * 14 }}
        data-testid="tree-row"
        data-node={row.id}
        data-pid={row.pid ?? undefined}
        data-led={led ?? undefined}
        data-analysed={row.stream === null ? undefined : String(!row.notAnalysed)}
        onClick={onPick}
      >
        <span className="st-caret" aria-hidden="true">
          {row.hasChildren && (
            <svg
              width="10"
              height="10"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2.4"
              strokeLinecap="round"
              strokeLinejoin="round"
              onClick={(e) => {
                e.stopPropagation();
                onToggle();
              }}
            >
              <path d={row.expanded ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
            </svg>
          )}
        </span>
        <TreeIconSvg icon={row.icon} />
        <span className="st-text">
          <span className="st-line">
            <span className="st-label" data-testid="tree-label" translate={rawLabel(row) ? "no" : undefined}>
              {rowLabel(row, t, fileName, l)}
            </span>
            {encrypted && (
              <Tooltip content={t(lockIds.tip)}>
                <span className="st-lock" role="img" aria-label={t(lockIds.name)} data-testid="tree-lock">
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                    <path d={LOCK_PATH} />
                  </svg>
                </span>
              </Tooltip>
            )}
            {kind?.type === "manifest" && kind.live && !dash && (
              <span className="st-live" data-testid="tree-live" translate="no">
                {t("tree-live-badge")}
              </span>
            )}
            {kind?.type === "manifest" && kind.live && dash && (
              <Tooltip content={t("tree-dash-live-tip")}>
                <span className="st-live st-live-dash" data-testid="tree-live">
                  <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" aria-hidden="true">
                    <path d={LIVE_PATH} />
                  </svg>
                  {t("tree-live-badge")}
                </span>
              </Tooltip>
            )}
            {dash && analyzed && (
              <span className="st-badge" data-testid="tree-analyzed">
                {t("tree-dash-analyzed")}
              </span>
            )}
            {row.pcr && (
              <span className="st-pcr" data-testid="tree-pcr" translate="no">
                PCR
              </span>
            )}
            {led !== null && <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />}
            {counts.length > 0 && (
              <Tooltip content={t("tree-count-tip")}>
                <span className="st-count mono" data-testid="tree-count" translate="no">
                  {counts.join(" ")}
                </span>
              </Tooltip>
            )}
          </span>
          <span className="st-info" data-testid="tree-info">
            <RowInfo row={row} live={live} programs={programs} t={t} l={l} action={action} />
          </span>
        </span>
        <span className={dash ? "st-pid st-pid-dash mono" : "st-pid mono"}>
          {nodeId !== null && (
            <span className="st-hex" data-testid="tree-dash-id" translate="no">
              {nodeId}
            </span>
          )}
          {kind?.type === "track" && (
            <Tooltip content={t("tree-track-id-tip")}>
              <span className="st-hex" data-testid="tree-track-id">
                {kind.track_id}
              </span>
            </Tooltip>
          )}
          {row.pid !== null && (
            <>
              <span className="st-hex" data-testid="tree-pid-hex">
                {formatPid(row.pid, upper)}
              </span>
              <span className="st-dec" data-testid="tree-pid-dec">
                {row.pid}
              </span>
            </>
          )}
        </span>
      </div>
    </Tooltip>
  );
}

/**
 * Variante d'une VOD dont les segments non listés ne sont pas encore reconstitués (`reconstructed`
 * absent) et dont la playlist a été lue : « Reconstituer les segments non listés » lui est proposé
 * (HLS.RECON.04). Un direct les reconstitue au contrôle, selon le réglage. Jamais sur un MPD : son
 * contrôle reconstitue de lui-même et « Analyser » attend son résultat (Ruling 46).
 */
function canReconstruct(root: StructureNode | null, row: TreeRow): boolean {
  const k = row.node?.kind;
  if (root?.kind.type !== "manifest" || isDash(root) || root.kind.live) return false;
  return k?.type === "variant" && k.error === null && k.reconstructed === null;
}

/** Playlist d'une ligne de l'arbre d'un manifeste (maître, variante, rendu ; un MPD est d'un seul tenant), ou `null`. */
function playlistOf(row: TreeRow): ManifestRef | null {
  const k = row.node?.kind;
  if (k?.type === "manifest" || k?.type === "dash_representation") return { type: "master" };
  if ((k?.type === "variant" || k?.type === "rendition") && k.dash != null) return { type: "master" };
  if (k?.type === "variant") return { type: "variant", variant: k.variant };
  if (k?.type === "rendition" && k.kind !== "closed_captions") return { type: "rendition", rendition: k.rendition };
  return null;
}

/** Representation d'un MPD (la vue Manifeste montre ses segments calculés), ou `null`. */
function representationOf(row: TreeRow): ChosenRep | null {
  const k = row.node?.kind;
  if (k?.type === "dash_representation") return "other";
  if (k?.type === "variant" && k.dash != null) return { type: "variant", variant: k.variant };
  if (k?.type === "rendition" && k.dash != null) return { type: "rendition", rendition: k.rendition };
  return null;
}

/** Representation audio d'un MPD : elle s'analyse (table des segments, événements ; DASH.VAR.03). */
function isAudioRep(row: TreeRow): boolean {
  const k = row.node?.kind;
  return k?.type === "rendition" && k.dash != null && k.kind === "audio";
}

/**
 * Ligne d'action sous la variante choisie (maquette) : « Analyser cette variante » (absente d'une
 * variante analysée ou injoignable) et, sur une VOD, « Reconstituer les segments non listés » ;
 * pendant l'attente de la reconstitution, « Annuler ». « Analyser » ne prend pas la tabulation
 * (Entrée sur la variante l'actionne) ; « Reconstituer » et « Annuler » la prennent.
 */
function ActionRow({
  row,
  shown,
  action,
  canCancel,
  busy,
  canReconstruct: reconstructable,
  reconstructing,
  onAnalyze,
  onReconstruct,
  onCancel,
}: {
  row: TreeRow;
  shown: boolean;
  action: VariantAction;
  /** Le moteur a rendu la session de la variante : seule l'attente qui l'a reçue s'annule. */
  canCancel: boolean;
  /** Une demande attend déjà (analyse ou reconstitution) : aucune autre ne se lance. */
  busy: boolean;
  canReconstruct: boolean;
  /** L'attente en cours est celle d'une reconstitution demandée. */
  reconstructing: boolean;
  onAnalyze: () => void;
  onReconstruct: () => void;
  onCancel: () => void;
}): JSX.Element | null {
  const t = useT();
  const k = row.node?.kind;
  if (!shown || (k?.type !== "variant" && !isAudioRep(row))) return null;
  if (k?.type !== "variant" && k?.type !== "rendition") return null;
  const dash = k.dash != null;
  const pending = action === "pending";
  if (pending) {
    // « Annuler » n'existe qu'une fois la session de la variante rendue, et à l'autre bord de la
    // ligne : un double clic sur « Analyser » ne peut pas l'atteindre.
    if (!canCancel) return null;
    return (
      <div role="none" className="st-actionrow st-actionrow-end" style={{ paddingLeft: 8 + (row.depth + 1) * 14 }} data-testid="tree-action-row">
        <Tooltip content={t(reconstructing ? "tree-reconstruct-cancel-tip" : "tree-analyze-cancel-tip")} shortcut="Esc">
          <button
            type="button"
            className="st-action"
            tabIndex={0}
            aria-keyshortcuts="Escape"
            data-testid="tree-analyze-cancel"
            onClick={(e) => {
              e.stopPropagation();
              onCancel();
            }}
          >
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
            {t("tree-analyze-cancel")}
          </button>
        </Tooltip>
      </div>
    );
  }
  const analyzable = !busy && !k.analyzed && k.error == null;
  if (!analyzable && !reconstructable) return null;
  return (
    <div role="none" className="st-actionrow" style={{ paddingLeft: 8 + (row.depth + 1) * 14 }} data-testid="tree-action-row">
      {analyzable && (
        <Tooltip content={t(k.type === "rendition" ? "tree-dash-analyze-audio-tip" : dash ? "tree-dash-analyze-tip" : "tree-analyze-variant-tip")}>
          <button
            type="button"
            className="st-action"
            tabIndex={-1}
            data-testid="tree-analyze-variant"
            onClick={(e) => {
              e.stopPropagation();
              onAnalyze();
            }}
          >
            <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M7 5l12 7-12 7z" />
            </svg>
            {t(dash ? "tree-dash-analyze" : "tree-analyze-variant")}
          </button>
        </Tooltip>
      )}
      {reconstructable && (
        <Tooltip content={t("tree-reconstruct-tip")}>
          <button
            type="button"
            className="st-action"
            data-testid="tree-reconstruct"
            onClick={(e) => {
              e.stopPropagation();
              onReconstruct();
            }}
          >
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M4 4v6h6M20 20v-6h-6M5.5 15a7 7 0 0 0 12 2.5M18.5 9a7 7 0 0 0-12-2.5" />
            </svg>
            {t("tree-reconstruct")}
          </button>
        </Tooltip>
      )}
    </div>
  );
}

/** Sélection d'un flux de l'arbre (store) ; une piste vidéo y amène l'image courante. */
function useSelect(): (row: TreeRow) => void {
  const store = useAppStore();
  return (row) => {
    if (row.stream !== null) store.getState().selectStream(row.stream.pid, row.stream.video);
  };
}

/** Ligne d'un flux sélectionné (store). */
function isSelected(row: TreeRow, selection: { pid: number | null; video: number | null }): boolean {
  if (row.stream === null) return false;
  if (row.stream.pid !== null) return row.stream.pid === selection.pid;
  return row.stream.video === selection.video && selection.video !== null;
}

/**
 * Ligne mise en évidence parmi `rows`, une au plus : plusieurs lignes peuvent désigner le flux
 * sélectionné (même `track_ID` sous plusieurs segments d'initialisation) ; celle que l'utilisateur a
 * choisie (`picked`), sinon la première.
 */
function selectedOf(rows: readonly TreeRow[], selection: { pid: number | null; video: number | null }, picked: string | null): TreeRow | null {
  const own = rows.filter((r) => isSelected(r, selection));
  return own.find((r) => r.id === picked) ?? own[0] ?? null;
}

/** Pied du panneau d'un MPD : « 2 Period · 4 AdaptationSet · 7 Representation ». */
function dashFooter(root: StructureNode, t: T, l: "fr" | "en"): string {
  const c = dashCounts(root);
  return dashCountsLabel(c, t("tree-dash-reps", { n: c.reps, count: formatInt(c.reps, l) }), t, l);
}

export function StructureTree({ query, onHide }: { query: StructureQuery; onHide?: () => void }): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const baseId = useId();
  const sessionId = useApp((s) => s.sessionId);
  const selection = useApp((s) => s.selection);
  const searching = useApp((s) => s.reportSearch);
  // Ouverture en cours : l'arbre arrive, ce n'est pas « aucun fichier ».
  const opening = useApp((s) => s.session?.state === "opening");
  const selectStream = useSelect();
  const failureText = useFailureText();
  const treeRef = useRef<HTMLDivElement>(null);
  const uncheckedOf = useUnchecked();
  // Analyse d'une variante demandée (store) : la session de la variante reste en ouverture le temps
  // de la reconstitution des segments (annulable) ; la variante n'est « analysée » que quand le
  // moteur le dit. Refus de la demande : dit sur la variante, propre à la session.
  const store = useAppStore();
  const pending = useApp(pendingVariant);
  const pendingRep = useApp(pendingRendition);
  const waiting = useApp(analysisPending);
  // Arbre d'avant la lecture faite à `ready` : il ne dit pas encore ce qui est analysé.
  const busy = waiting || query.held;
  const canCancel = useApp(cancellable);
  const reconstructing = useApp((s) => pendingAction(s) === "reconstruct");
  const [cancelFailure, setCancelFailure] = useState<{ session: number | null; message: string } | null>(null);
  const [refusal, setRefusal] = useState<{ session: number; row: string; message: string } | null>(null);
  /**
   * Analyse (`analyze`) ou « Reconstituer les segments non listés » (`reconstruct`, VOD) de la
   * variante de `row` : même attente, annulable, et même refus dit sur la variante.
   */
  const requestVariant = (row: TreeRow, how: "analyze" | "reconstruct"): void => {
    const k = row.node?.kind;
    if (sessionId === null || busy || (k?.type !== "variant" && k?.type !== "rendition")) return;
    if (k.error != null || (k.type === "rendition" && !isAudioRep(row))) return;
    if (how === "analyze" && k.analyzed) return;
    if (how === "reconstruct" && !canReconstruct(root, row)) return;
    const session = sessionId;
    setRefusal(null);
    setCancelFailure(null);
    // Ce qui est analysé avant la demande : l'annulation y revient.
    const was = root === null ? undefined : analyzedOf(root)?.kind;
    const previous: VariantTarget | null =
      was?.type === "variant"
        ? { kind: "variant", index: was.variant }
        : was?.type === "rendition"
          ? { kind: "rendition", index: was.rendition }
          : null;
    const st = store.getState();
    const rep = representationOf(row);
    if (rep !== null && rep !== "other") st.chooseAnalyzed(rep);
    const sent =
      k.type === "rendition"
        ? st.analyzeRendition(k.rendition, previous)
        : how === "reconstruct"
          ? st.reconstructVariant(k.variant, previous)
          : st.analyzeVariant(k.variant, previous);
    sent.catch((e: unknown) => setRefusal({ session, row: row.id, message: failureText(asFailure(e)).message }));
  };
  const analyzeVariant = (row: TreeRow): void => requestVariant(row, "analyze");
  // Abandon de l'attente (Échap, Entrée sur la variante, « Annuler ») : retour à l'analyse d'avant, ou
  // au manifeste seul, sur le même état de manifeste (le moteur garde contrôle et identifiants).
  const cancelWait = (): void => {
    const session = sessionId;
    setCancelFailure(null);
    store
      .getState()
      .cancelVariant()
      .catch((e: unknown) => setCancelFailure({ session, message: failureText(asFailure(e)).message }));
  };
  const isPending = (node: StructureNode): boolean =>
    node.kind.type === "variant"
      ? pending === node.kind.variant
      : node.kind.type === "rendition" && pendingRep !== null && pendingRep === node.kind.rendition;
  const actionOf = (row: TreeRow): VariantAction => {
    if (row.node !== null && isPending(row.node)) return "pending";
    if (refusal !== null && refusal.session === sessionId && refusal.row === row.id) return { failed: refusal.message };
    return null;
  };
  const [folds, setFolds] = useState<{ owner: number | null; open: ReadonlyMap<string, boolean> }>({
    owner: null,
    open: new Map(),
  });
  const [activeState, setActiveState] = useState<{ owner: number | null; id: string } | null>(null);
  /** Ligne de flux choisie. */
  const [picked, setPicked] = useState<{ owner: number | null; id: string } | null>(null);

  const state = query.state;
  const value = state.status === "ready" ? state.value : state.status === "idle" ? null : state.previous;
  const root = value?.root ?? null;
  const dash = isDash(root);
  // Propriétaire des nœuds repliés ou dépliés par l'utilisateur (`open`) et de la ligne active. MPD :
  // le manifeste, d'une analyse à l'autre (analyse, retour, annulation). Sinon la session, ou celle
  // d'où la variante est demandée tant qu'elle attend.
  const treeOwner = useApp((st) => (dash ? manifestSession(st) : (waitingRequest(st)?.from ?? st.sessionId)));
  const chosenFolds = folds.owner === treeOwner ? folds.open : new Map<string, boolean>();
  // Tout est déplié, sauf les Period d'un MPD après la première ; le choix de l'utilisateur prime.
  const collapsedIds = new Set([...chosenFolds].filter(([, open]) => !open).map(([id]) => id));
  if (root !== null && dash) {
    const analyzedNode = analyzedOf(root);
    for (const id of foldedPeriods(root, (node) => node === analyzedNode || isPending(node))) if (!chosenFolds.has(id)) collapsedIds.add(id);
  }
  const live = root?.kind.type === "manifest" && root.kind.live;
  const rows = root === null ? [] : treeRows(root, collapsedIds);
  const counts = root === null ? null : treeCounts(root);
  const selectedRow = selectedOf(rows, selection, picked !== null && picked.owner === treeOwner ? picked.id : null);
  const activeId =
    (activeState !== null && activeState.owner === treeOwner && rows.some((r) => r.id === activeState.id)
      ? activeState.id
      : null) ??
    selectedRow?.id ??
    rows[0]?.id ??
    null;
  const at = rows.findIndex((r) => r.id === activeId);
  const activeRow = rows[at];
  // Ligne active décrite au clavier : région visible tant que l'arbre a le focus.
  const [focused, setFocused] = useState(false);
  const descId = `${baseId}-active`;
  const domId = (id: string): string => `${baseId}-${id.replace(/[^a-zA-Z0-9_-]/g, "_")}`;

  // Ligne active gardée en vue.
  useEffect(() => {
    if (activeId === null) return;
    document.getElementById(domId(activeId))?.scrollIntoView?.({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- domId dérive de baseId, stable
  }, [activeId, baseId]);

  const setActive = (id: string): void => setActiveState({ owner: treeOwner, id });
  // Choix d'une ligne : un flux devient la sélection ; le manifeste, une variante ou un rendu, la
  // playlist de la vue Manifeste (UI.MANIFEST.01).
  const select = (row: TreeRow): void => {
    const ref = playlistOf(row);
    if (ref !== null) store.getState().showManifest(ref, null, null, representationOf(row));
    if (row.stream !== null) setPicked({ owner: treeOwner, id: row.id });
    selectStream(row);
  };
  const toggle = (row: TreeRow, open?: boolean): void => {
    setFolds({ owner: treeOwner, open: new Map(chosenFolds).set(row.id, open ?? !row.expanded) });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (rows.length === 0) return;
    const row = rows[at];
    const go = (i: number): void => {
      const target = rows[Math.max(0, Math.min(rows.length - 1, i))];
      if (target !== undefined) setActive(target.id);
    };
    switch (e.key) {
      case "ArrowDown":
        go(at + 1);
        break;
      case "ArrowUp":
        go(at <= 0 ? 0 : at - 1);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(rows.length - 1);
        break;
      case "ArrowRight":
        if (row === undefined) return;
        if (row.hasChildren && !row.expanded) toggle(row, true);
        else if (row.hasChildren) go(at + 1);
        break;
      case "ArrowLeft": {
        if (row === undefined) return;
        if (row.hasChildren && row.expanded) toggle(row, false);
        else if (row.parent !== null) {
          const parent = rows.findIndex((r) => r.id === row.parent);
          if (parent >= 0) go(parent);
        }
        break;
      }
      case "Escape":
        // Abandon de l'attente d'une variante ; rien à abandonner : touche laissée à qui la veut.
        if (!canCancel) return;
        cancelWait();
        break;
      case "Enter":
      case " ": {
        if (row === undefined) return;
        const k = row.node?.kind;
        if (e.key === "Enter" && (k?.type === "variant" || (k?.type === "rendition" && isAudioRep(row)))) {
          if (row.node !== null && isPending(row.node)) {
            if (canCancel) cancelWait();
          } else if (k.analyzed) {
            // Variante analysée : sa première piste vidéo (sous-arbre déplié) est sélectionnée.
            const sub = rows.slice(at + 1).find((r) => r.stream?.video != null && r.depth > row.depth);
            if (sub !== undefined) {
              setActive(sub.id);
              select(sub);
            }
          } else analyzeVariant(row);
        } else select(row);
        break;
      }
      default:
        return;
    }
    e.preventDefault();
  };

  let body: JSX.Element;
  if (root === null) {
    if (state.status === "error") body = <ViewError error={state.error} onRetry={query.retry} />;
    else if (state.status === "loading" || opening) body = <LoadingState />;
    else body = <EmptyState led="off" title={t("tree-empty")} body={t("tree-empty-body")} />;
  } else {
    const c = counts ?? { programs: 0, streams: 0, tables: 0, variants: 0, renditions: 0, tracks: 0 };
    body = (
      <>
        {state.status === "error" && (
          <div className="st-alert" role="alert" data-testid="tree-alert">
            <ViewError error={state.error} onRetry={query.retry} />
          </div>
        )}
        <Tooltip content={t("tree-tip")} hover={false}>
          <div
            ref={treeRef}
            role="tree"
            aria-label={t("tree-label")}
            aria-activedescendant={activeId === null ? undefined : domId(activeId)}
            aria-busy={state.status === "loading" ? true : undefined}
            tabIndex={0}
            className="st-tree"
            data-testid="tree"
            onKeyDown={onKeyDown}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
          >
            {rows.map((row) => (
              <Fragment key={row.id}>
              <Row
                row={row}
                dash={dash}
                live={live}
                programs={c.programs}
                domId={domId(row.id)}
                active={row.id === activeId}
                describedBy={row.id === activeId ? descId : undefined}
                selected={row === selectedRow}
                action={actionOf(row)}
                unchecked={uncheckedOf(row)}
                onPick={() => {
                  setActive(row.id);
                  treeRef.current?.focus({ preventScroll: true });
                  select(row);
                }}
                onToggle={() => {
                  setActive(row.id);
                  toggle(row);
                }}
              />
              <ActionRow
                row={row}
                shown={row.id === activeId || actionOf(row) !== null}
                action={actionOf(row)}
                canCancel={canCancel}
                busy={busy}
                canReconstruct={!busy && canReconstruct(root, row)}
                reconstructing={reconstructing}
                onAnalyze={() => {
                  setActive(row.id);
                  treeRef.current?.focus({ preventScroll: true });
                  analyzeVariant(row);
                }}
                onReconstruct={() => {
                  setActive(row.id);
                  // Focus rendu à l'arbre ; « Annuler » le prend dès que l'attente est annulable.
                  treeRef.current?.focus({ preventScroll: true });
                  requestVariant(row, "reconstruct");
                }}
                onCancel={() => {
                  treeRef.current?.focus({ preventScroll: true });
                  cancelWait();
                }}
              />
              </Fragment>
            ))}
          </div>
        </Tooltip>
        <div id={descId} className="st-active-desc" data-testid="tree-active-desc" hidden={!focused}>
          {activeRow === undefined
            ? ""
            : [dashLead(activeRow, live, t, l), rowTip(activeRow, t, n, actionOf(activeRow), reconstructing, uncheckedOf(activeRow))].filter((x) => x !== null).join(" — ")}
        </div>
        {cancelFailure !== null && cancelFailure.session === sessionId && (
          <div className="st-alert" role="alert" data-testid="tree-cancel-error">
            {t("tree-cancel-failed", { reason: cancelFailure.message })}
          </div>
        )}
        {isTts(root) && <TtsNotice />}
        {searching && (
          <Tooltip content={t("tree-search-note-tip")}>
            <div className="st-note" data-testid="tree-search-note" tabIndex={0} role="note">
              <Led state="info" size={11} label={t(LED_LABEL_IDS.info)} />
              <span>{t("tree-search-note")}</span>
            </div>
          </Tooltip>
        )}
        <div className="st-footer" data-testid="tree-footer">
          {(root.kind.type === "bmff"
            ? [
                t("tree-footer-tracks", { n: c.tracks, count: n(c.tracks) }),
                root.kind.fragments !== null
                  ? t("tree-bmff-fragments", { n: root.kind.fragments, count: n(root.kind.fragments) })
                  : root.kind.kind === "mp4" || root.kind.kind === "mov"
                    ? t("tree-bmff-not-fragmented")
                    : null,
              ].filter((x): x is string => x !== null)
            : dash
            ? [dashFooter(root, t, l)]
            : root.kind.type === "manifest"
            ? [
                t("tree-footer-variants", { n: c.variants, count: n(c.variants) }),
                t("tree-footer-renditions", { n: c.renditions, count: n(c.renditions) }),
              ]
            : [
                t("tree-footer-programs", { n: c.programs, count: n(c.programs) }),
                t("tree-footer-streams", { n: c.streams, count: n(c.streams) }),
                t("tree-footer-tables", { n: c.tables, count: n(c.tables) }),
              ]
          ).join(" · ")}
        </div>
      </>
    );
  }

  return (
    <div className="st" data-testid="structure-tree">
      <div className="st-head">
        <span className="st-title">{t("tree-title")}</span>
        <div className="st-spacer" />
        {onHide !== undefined && (
          <Tooltip content={t("tree-hide-tip")} shortcut={PANEL_SHORTCUTS.structure}>
            <button type="button" className="st-icon-button" aria-label={t("tree-hide")} data-testid="tree-hide" onClick={onHide}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M15 6l-6 6 6 6" />
              </svg>
            </button>
          </Tooltip>
        )}
      </div>
      <div className="st-cols" aria-hidden="true">
        <Tooltip content={t("tree-col-hier-tip")}>
          <span className="st-col-hier">{t("tree-col-hier")}</span>
        </Tooltip>
        <Tooltip content={t(dash ? "tree-dash-col-id-tip" : "tree-col-pid-tip")}>
          <span className="st-col-pid" translate="no" data-testid="tree-col-id">
            {dash ? "ID" : "PID"}
          </span>
        </Tooltip>
      </div>
      {body}
    </div>
  );
}

/**
 * Rail du panneau replié (STRUCT.TREE.08) : bouton qui le déplie, puis une icône par flux (avec sa
 * LED) dont un clic sélectionne le flux. Un seul arrêt de tabulation pour les icônes (flèches haut
 * et bas entre elles).
 */
export function StructureRail({ query, onShow }: { query: StructureQuery; onShow: () => void }): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const sessionId = useApp((s) => s.sessionId);
  const selection = useApp((s) => s.selection);
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const fileName = useApp((s) => s.session?.file?.name ?? null);
  const select = useSelect();
  const uncheckedOf = useUnchecked();
  const [focusState, setFocusState] = useState<{ owner: number | null; id: string } | null>(null);
  const [picked, setPicked] = useState<{ owner: number | null; id: string } | null>(null);
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  const state = query.state;
  const value = state.status === "ready" ? state.value : state.status === "idle" ? null : state.previous;
  const rows = value === null ? [] : streamRows(value.root);
  const selectedRow = selectedOf(rows, selection, picked !== null && picked.owner === sessionId ? picked.id : null);
  const current =
    (focusState !== null && focusState.owner === sessionId && rows.some((r) => r.id === focusState.id) ? focusState.id : null) ??
    selectedRow?.id ??
    rows[0]?.id ??
    null;

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    const at = rows.findIndex((r) => r.id === current);
    let next: number;
    switch (e.key) {
      case "ArrowDown":
        next = Math.min(rows.length - 1, at + 1);
        break;
      case "ArrowUp":
        next = Math.max(0, at - 1);
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = rows.length - 1;
        break;
      default:
        return;
    }
    e.preventDefault();
    const target = rows[next];
    if (target === undefined) return;
    setFocusState({ owner: sessionId, id: target.id });
    buttons.current.get(target.id)?.focus();
  };

  return (
    <div className="rail rail-structure st-rail" data-testid="rail-structure">
      <Tooltip content={t("tree-show-tip")} shortcut={PANEL_SHORTCUTS.structure}>
        <button type="button" className="rail-button" aria-label={t("rail-structure")} aria-expanded={false} onClick={onShow}>
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M9 6l6 6-6 6" />
          </svg>
        </button>
      </Tooltip>
      {rows.length > 0 && (
        <>
          <div className="st-rail-sep" aria-hidden="true" />
          <div role="toolbar" aria-orientation="vertical" aria-label={t("tree-rail-label")} className="st-rail-items" onKeyDown={onKeyDown}>
            {rows.map((row) => {
              const unchecked = uncheckedOf(row);
              const own = rowLed(row);
              const led: LedState | null = own === "ok" ? (unchecked?.led ?? own) : own;
              const label = rowLabel(row, t, fileName, l);
              const pid = row.pid === null ? "" : formatPid(row.pid, upper);
              const tip = t("tree-rail-item-tip", {
                label,
                pid,
                state: railState(row, t, n, unchecked),
              });
              const selected = row === selectedRow;
              return (
                <Tooltip key={row.id} content={tip}>
                  <button
                    type="button"
                    ref={(el) => {
                      if (el === null) buttons.current.delete(row.id);
                      else buttons.current.set(row.id, el);
                    }}
                    className={selected ? "st-rail-item st-rail-selected" : row.notAnalysed ? "st-rail-item st-na" : "st-rail-item"}
                    tabIndex={row.id === current ? 0 : -1}
                    aria-label={pid === "" ? label : `${label} ${pid}`}
                    aria-pressed={selected}
                    data-testid="rail-stream"
                    data-pid={row.pid ?? undefined}
                    onFocus={() => setFocusState({ owner: sessionId, id: row.id })}
                    onClick={() => {
                      setPicked({ owner: sessionId, id: row.id });
                      select(row);
                    }}
                  >
                    <TreeIconSvg icon={row.icon} size={16} />
                    {led !== null && (
                      <span className="st-rail-led">
                        <Led state={led} size={9} label={t(LED_LABEL_IDS[led])} />
                      </span>
                    )}
                  </button>
                </Tooltip>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
