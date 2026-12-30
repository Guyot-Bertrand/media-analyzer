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
import { degradedDetail, isDegraded, isLost, lostDetail, lostLabel, typeLetter } from "./lost";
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

/**
 * Le décodeur n'a pas pu rendre l'image. Un autre échec (lecture, horodatage en double, rendu) ne dit
 * rien de l'image elle-même.
 */
function refusedByDecoder(r: ThumbResult | undefined): boolean {
  if (r?.type !== "failed") return false;
  return r.error.type === "not_decodable" || (r.error.type === "decode" && r.error.message.id === "decode-failed");
}

/** Marque d'une image abîmée, ou qui peut dépendre d'une image perdue : picto et texte. */
function DegradedMark({ besideLed }: { besideLed: boolean }): JSX.Element {
  const t = useT();
  return (
    <span className={besideLed ? "thumb-degraded beside-led" : "thumb-degraded"} data-testid="thumb-degraded">
      <svg width="8" height="8" viewBox="0 0 8 8" fill="none" stroke="currentColor" strokeWidth="1.2" strokeLinejoin="round" aria-hidden="true">
        <path d="M3.6.6h-3v6.8h2.2l.8-2.6-1.6-1.4zM5.6.6h1.8v6.8H4.8l.9-3.4L4 2.8z" />
      </svg>
      {t("lost-degraded")}
    </span>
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
  const unknownType = i.picture === "UNKNOWN";
  const typeText = i.rap.type === "idr" && !unknownType ? "IDR" : typeLetter(i.picture);
  const refusedImage = refusedByDecoder(result);
  const indexes = t("thumb-tip-indexes", { dec: p.n(i.decode_idx), pres: p.n(i.pres_idx) });
  let tip: string;
  if (isLost(i)) {
    tip = [indexes, ...lostDetail(t, i)].join("\n");
  } else {
    const parts = [indexes, t("thumb-tip-offset", { offset: p.n(i.offset) })];
    if (i.packet !== null) parts.push(t("thumb-tip-packet", { packet: p.n(i.packet) }));
    parts.push(
      i.pts_unknown === true
        ? t("lost-pts-unknown")
        : i.pts === null
          ? t("thumb-tip-no-pts")
          : t(i.pts_estimated ? "thumb-tip-pts-estimated" : "thumb-tip-pts", { pts: p.n(i.pts) }),
    );
    tip = parts.join(t("thumb-tip-sep"));
    if (!i.decodable) tip += `\n${t("thumb-tip-undecodable")}`;
    const why = degradedDetail(t, i);
    // Le refus du décodeur dit déjà de quoi celle-ci peut dépendre.
    const named = result?.type === "failed" && result.error.type === "not_decodable" && (result.error.reason === "missing_reference" || result.error.reason === "absent_segment");
    if (why !== null && !named) tip += `\n${why}`;
  }
  if (unknownType) tip += `\n${t("type-unknown-tip")}`;
  if (imageError !== null) tip += `\n${imageError}`;
  const degraded = isDegraded(i) && i.decodable && !refusedImage;
  let said = isLost(i) ? lostLabel(t, i.lost) : unknownType ? t("type-unknown") : typeText;
  if (!isLost(i) && (!i.decodable || refusedImage)) said = t("thumb-label-undecodable", { type: said });
  if (degraded) said = t("thumb-label-degraded", { type: said });
  return (
    <Tooltip content={tip}>
      <button
        type="button"
        role="option"
        aria-selected={p.isCurrent}
        tabIndex={p.tabStop ? 0 : -1}
        aria-label={t("thumb-label", { pres: p.n(i.pres_idx), type: said })}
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
          {isLost(i) ? (
            <span className="thumb-bad thumb-lost" data-testid="thumb-lost">
              <span className="thumb-lost-text">{lostLabel(t, i.lost)}</span>
            </span>
          ) : i.decodable && !refusedImage ? (
            <ThumbImage result={result} failed={imageError !== null} draw={p.draw} restorations={p.restorations} />
          ) : (
            <span className="thumb-bad" data-testid="thumb-undecodable">
              {t("thumb-undecodable")}
            </span>
          )}
          <span className={`thumb-type thumb-type-${i.picture.toLowerCase()} mono`} data-testid="thumb-type" translate="no">
            {typeText}
          </span>
          {degraded && <DegradedMark besideLed={issue !== undefined} />}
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
