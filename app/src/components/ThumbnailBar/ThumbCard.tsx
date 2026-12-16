// Vignette de la barre : bouton d'option (badge de type, index de décodage et de présentation,
// unités de paramètres, LED des messages) et son image, un canevas 2D recopié du rendu partagé.
import type { FrameItem } from "@contract";
import { useLayoutEffect, useRef, useState, type JSX } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import type { FrameResult } from "../../video/feed";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { paramTags } from "./thumbnails";

/** Issue d'une vignette : celle du moteur, ou l'échec du transport qui l'a empêchée. */
export type ThumbResult = FrameResult | { type: "transport"; failure: TransportFailure };

type ReadyResult = Extract<FrameResult, { type: "ready" }>;

/** Image d'une vignette : canevas 2D recopié du rendu partagé. */
function ThumbImage({
  result,
  failed,
  draw,
  restorations,
}: {
  result: ThumbResult | undefined;
  /** Vignette impossible (demande refusée, rendu indisponible) : jamais « en cours ». */
  failed: boolean;
  draw: (canvas: HTMLCanvasElement, r: ReadyResult) => boolean;
  restorations: number;
}): JSX.Element {
  const ref = useRef<HTMLCanvasElement>(null);
  const [drawn, setDrawn] = useState<ThumbResult | null>(null);
  useLayoutEffect(() => {
    const canvas = ref.current;
    if (canvas === null || failed || result?.type !== "ready") return;
    const ok = draw(canvas, result);
    // Contexte perdu : rien de dessiné, à refaire à sa restauration.
    queueMicrotask(() => setDrawn(ok ? result : null));
  }, [result, failed, draw, restorations]);
  const state = failed
    ? "failed"
    : result === undefined ? "loading" : result.type !== "ready" ? "failed" : drawn === result ? "ready" : "loading";
  return (
    <canvas
      ref={ref}
      className="thumb-canvas"
      data-state={state}
      aria-hidden="true"
      hidden={state !== "ready"}
    />
  );
}

export interface ThumbCardProps {
  item: FrameItem;
  /** Image courante de la piste. */
  isCurrent: boolean;
  /** Arrêt de tabulation de la liste (une seule vignette). */
  tabStop: boolean;
  /** Hauteur de l'image de la vignette. */
  imgH: number;
  /** Issue de la vignette ; `undefined` tant qu'elle n'est pas lue. */
  result: ThumbResult | undefined;
  /** Refus de l'ensemble demandé, pour une image restée sans ticket ; sinon `null`. */
  refused: EngineFailure | TransportFailure | null;
  rendererFailed: boolean;
  /** Gravité du message le plus sévère sur cette image. */
  issue: "error" | "warning" | undefined;
  draw: (canvas: HTMLCanvasElement, r: ReadyResult) => boolean;
  restorations: number;
  /** Entier formaté selon la langue. */
  n: (v: number) => string;
  onSelect: () => void;
}

export function ThumbCard(p: ThumbCardProps): JSX.Element {
  const { item: i, result, refused, issue } = p;
  const t = useT();
  const failureText = useFailureText();
  const imageError = p.rendererFailed
    ? t("thumb-render-unavailable")
    : refused !== null
      ? failureText(refused).message
      : result?.type === "failed"
        ? failureText(new EngineFailure(result.error)).message
        : result?.type === "transport"
          ? failureText(result.failure).message
          : null;
  const typeText = i.rap.type === "idr" ? "IDR" : i.picture;
  const parts = [t("thumb-tip-indexes", { dec: p.n(i.decode_idx), pres: p.n(i.pres_idx) })];
  parts.push(t("thumb-tip-offset", { offset: p.n(i.offset) }));
  if (i.packet !== null) parts.push(t("thumb-tip-packet", { packet: p.n(i.packet) }));
  parts.push(
    i.pts === null
      ? t("thumb-tip-no-pts")
      : t(i.pts_estimated ? "thumb-tip-pts-estimated" : "thumb-tip-pts", { pts: p.n(i.pts) }),
  );
  let tip = parts.join(t("thumb-tip-sep"));
  if (!i.decodable) tip += `\n${t("thumb-tip-undecodable")}`;
  if (i.damaged) tip += `\n${t("thumb-tip-damaged")}`;
  if (imageError !== null) tip += `\n${imageError}`;
  return (
    <Tooltip content={tip}>
      <button
        type="button"
        role="option"
        aria-selected={p.isCurrent}
        tabIndex={p.tabStop ? 0 : -1}
        aria-label={t("thumb-label", { pres: p.n(i.pres_idx), type: typeText })}
        className={p.isCurrent ? "thumb current" : "thumb"}
        data-testid="thumb"
        data-pres={i.pres_idx}
        data-dec={i.decode_idx}
        data-picture={i.picture}
        data-rap={i.rap.type}
        data-closed-gop={i.rap.type === "intra" ? i.rap.closed_gop : undefined}
        data-decodable={i.decodable}
        onClick={p.onSelect}
      >
        <span className="thumb-image" style={{ height: p.imgH }}>
          {i.decodable ? (
            <ThumbImage result={result} failed={imageError !== null} draw={p.draw} restorations={p.restorations} />
          ) : (
            <span className="thumb-bad" data-testid="thumb-undecodable">
              {t("thumb-undecodable")}
            </span>
          )}
          <span className={`thumb-type thumb-type-${i.picture.toLowerCase()} mono`} data-testid="thumb-type" translate="no">
            {typeText}
          </span>
          {issue !== undefined && (
            <span className="thumb-led">
              <Led state={issue === "error" ? "err" : "warn"} size={11} label={t(LED_LABEL_IDS[issue === "error" ? "err" : "warn"])} />
            </span>
          )}
          <span className="thumb-tags">
            {paramTags(i.param_sets).map((tag) => (
              <span key={tag} className="thumb-tag mono" data-testid="thumb-tag" translate="no">
                {tag}
              </span>
            ))}
          </span>
        </span>
        <span className="thumb-nums mono">
          <span className="thumb-dec" data-testid="thumb-dec">
            {p.n(i.decode_idx)}
          </span>
          <span className="thumb-pres" data-testid="thumb-pres">
            {t("thumb-pres", { pres: p.n(i.pres_idx) })}
          </span>
        </span>
      </button>
    </Tooltip>
  );
}
