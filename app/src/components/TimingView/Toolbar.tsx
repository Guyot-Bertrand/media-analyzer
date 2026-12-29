// Barre d'outils de l'onglet Timing : vidéo, audio comparé, zoom, défaut précédent et suivant, et valeurs à
// l'image courante, lues en texte.
import type { AudioChoice, StructureNode } from "@contract";
import type { JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { codecOf } from "../AppShell/StreamHead";
import { CODEC_SHORT_NAMES, pidHex } from "../DataPanel/labels";
import { Tooltip } from "../Tooltip/Tooltip";
import type { Span } from "./axis";
import { lengthText, timeText } from "./format";

export const TIMING_SHORTCUTS = { zoomIn: "Ctrl++", zoomInShift: "Ctrl+Shift++", zoomInEquals: "Ctrl+=", zoomOut: "Ctrl+-", all: "Ctrl+0" } as const;

export interface Readout {
  text: string;
  tip: string;
}

export function Toolbar({
  root,
  video,
  audio,
  onAudio,
  window,
  onZoom,
  onAll,
  defects,
  onDefect,
  readout,
}: {
  root: StructureNode | null;
  video: number;
  audio: readonly AudioChoice[];
  onAudio: (track: number) => void;
  /** `null` : tout le fichier. */
  window: Span | null;
  onZoom: (factor: number) => void;
  onAll: () => void;
  /** Défaut choisi (rang, −1 : aucun), nombre listé et nombre total. */
  defects: { at: number; listed: number; total: number };
  onDefect: (at: number) => void;
  readout: Readout;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const file = useApp((s) => s.session?.file ?? null);
  const videos = file?.videos ?? [];
  const ts = file?.root.type === "transport_stream";
  const nameOf = (id: number, codec: string | null): string =>
    [ts ? pidHex(id) : file?.root.type === "raw_es" ? null : t("stream-head-track", { id: String(id) }), codec].filter((x) => x !== null && x !== "").join(" · ");
  const videoName = (id: number): string => {
    const codec = videos.find((v) => v.video === id)?.codec;
    return nameOf(id, codec === undefined ? null : CODEC_SHORT_NAMES[codec]);
  };
  const audioName = (id: number): string => nameOf(id, codecOf(root, id));
  const compared = audio.find((a) => a.compared)?.track ?? audio[0]?.track ?? null;
  const step = (delta: 1 | -1): number => (defects.at < 0 ? (delta > 0 ? 0 : defects.listed - 1) : defects.at + delta);
  const can = (delta: 1 | -1): boolean => step(delta) >= 0 && step(delta) < defects.listed;
  const go = (delta: 1 | -1) => (): void => {
    if (can(delta)) onDefect(step(delta));
  };
  return (
    <div className="tm-toolbar" role="toolbar" aria-label={t("timing-tools")}>
      <span className="tm-pick">
        <span className="tm-dim">{t("timing-video")}</span>
        {videos.length > 1 ? (
          <Tooltip content={t("timing-video-tip")}>
            <select
              className="tm-select mono"
              data-testid="timing-video"
              aria-label={t("timing-video")}
              value={video}
              onChange={(e) => {
                const id = Number(e.target.value);
                store.getState().selectStream(ts ? id : null, id);
              }}
            >
              {videos.map((v) => (
                <option key={v.video} value={v.video}>
                  {videoName(v.video)}
                </option>
              ))}
            </select>
          </Tooltip>
        ) : (
          <span className="mono">{videoName(video)}</span>
        )}
      </span>
      <span className="tm-pick">
        <span className="tm-dim">{t("timing-audio")}</span>
        {audio.length > 1 && compared !== null ? (
          <Tooltip content={t("timing-audio-tip")}>
            <select className="tm-select mono" data-testid="timing-audio" aria-label={t("timing-audio")} value={compared} onChange={(e) => onAudio(Number(e.target.value))}>
              {audio.map((a) => (
                <option key={a.track} value={a.track}>
                  {audioName(a.track)}
                </option>
              ))}
            </select>
          </Tooltip>
        ) : (
          <span className={compared === null ? "tm-dim" : "mono"}>{compared === null ? t("timing-audio-none") : audioName(compared)}</span>
        )}
      </span>
      <div className="tm-zoom" role="group" aria-label={t("timing-zoom")}>
        <Tooltip content={t("timing-zoom-out-tip")} shortcut={TIMING_SHORTCUTS.zoomOut}>
          <button type="button" className="tm-icon" data-testid="timing-zoom-out" aria-label={t("timing-zoom-out")} aria-disabled={window === null || undefined} onClick={() => onZoom(2)}>
            −
          </button>
        </Tooltip>
        <Tooltip content={window === null ? t("timing-zoom-all-tip") : `${t("timing-zoom-span", { from: timeText(window[0]), to: timeText(window[1]) })} ${t("timing-zoom-all-tip")}`} shortcut={TIMING_SHORTCUTS.all}>
          <button type="button" className="tm-window mono" data-testid="timing-zoom-all" onClick={onAll}>
            {window === null ? t("timing-zoom-all") : lengthText(window[1] - window[0], l, t)}
          </button>
        </Tooltip>
        <Tooltip content={t("timing-zoom-in-tip")} shortcut={TIMING_SHORTCUTS.zoomIn}>
          <button type="button" className="tm-icon" data-testid="timing-zoom-in" aria-label={t("timing-zoom-in")} onClick={() => onZoom(0.5)}>
            +
          </button>
        </Tooltip>
      </div>
      {defects.listed > 0 && (
        <div className="tm-nav" role="group" aria-label={t("timing-nav")}>
          <Tooltip content={t("timing-prev-tip")}>
            <button type="button" className="tm-icon tm-framed" data-testid="timing-prev" aria-label={t("timing-prev")} aria-disabled={!can(-1) || undefined} onClick={go(-1)}>
              ‹
            </button>
          </Tooltip>
          <span data-testid="timing-position" className="tm-position">
            {defects.at < 0 ? t("timing-position-none", { n: defects.total, count: formatInt(defects.total, l) }) : t("timing-position", { at: formatInt(defects.at + 1, l), count: formatInt(defects.total, l) })}
          </span>
          <Tooltip content={t("timing-next-tip")}>
            <button type="button" className="tm-icon tm-framed" data-testid="timing-next" aria-label={t("timing-next")} aria-disabled={!can(1) || undefined} onClick={go(1)}>
              ›
            </button>
          </Tooltip>
        </div>
      )}
      <div className="tm-spacer" />
      <Tooltip content={readout.tip}>
        <span className="tm-status mono" role="status" aria-label={t("timing-status")} data-testid="timing-status" tabIndex={0}>
          <span className="tm-status-mark" aria-hidden="true" />
          <span className="tm-status-text">{readout.text}</span>
        </span>
      </Tooltip>
    </div>
  );
}
