// Panneau Buffer : les bandes du modèle choisi, sur l'axe commun, ou la raison de leur absence. Une passe pas finie,
// des règles non jugées ou coupées se disent au-dessus des courbes, avec le bouton utile ; une estimation a toujours
// son bandeau. Fenêtre d'une seconde au plus : le détail exact, avec le numéro et le type de chaque image.
import type { Analyses, EpisodeView, Series, TimingSeries, TimingView } from "@contract";
import type { JSX } from "react";
import { EngineFailure } from "../../api/errors";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import type { TimingState } from "../../store/app";
import { useApp } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { isRewritten } from "../VideoSheet/check";
import { TimeAxis, placeOf } from "./AxisMarks";
import { BAND_COLORS, BufferBand } from "./BufferBand";
import { EstimateBanner } from "./EstimateBanner";
import { ModelMenu } from "./ModelMenu";
import { Launch, Reopen, Stop } from "./PassBanner";
import { type Span, TICKS_PER_S } from "./axis";
import { type Band, type BufferCurve, type BufferModel, type FillUnit, BAND_TIPS, bandName, bufferGaps, cpbUnsure, fillText, guessed, missingText, modelGaps, sizeText } from "./buffers";
import { behindText, gapsText, partialWhy, timeText, waitText } from "./format";

/** Bandes montrées, sans celles que l'utilisateur a retirées. */
export const bandsOf = (m: BufferModel, hidden: TimingState["hidden"]): Band[] => (m.bands.length > 1 ? m.bands.filter((b) => !hidden.includes(b.id)) : m.bands);

/** Un pourcentage demande la taille : connue, et pour toutes les bandes. */
export const unitOf = (m: BufferModel, wanted: FillUnit): FillUnit => (m.bands.every((b) => (b.info.max ?? 0) > 0) ? wanted : "bits");

const seriesOf = (s: TimingSeries | null, id: BufferCurve): Series | null => s?.series.find((x) => x.curve === id) ?? null;

/** En-tête : modèle, bandes et échelle. */
export function BufferTools({
  models,
  shown,
  episodes,
  hidden,
  unit,
  onModel,
  onToggle,
  onUnit,
}: {
  models: readonly BufferModel[];
  shown: BufferModel;
  episodes: readonly EpisodeView[];
  hidden: TimingState["hidden"];
  /** Échelle voulue par l'utilisateur. */
  unit: FillUnit;
  onModel: (key: string) => void;
  onToggle: (id: BufferCurve) => void;
  onUnit: (unit: FillUnit) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const actual = unitOf(shown, unit);
  const sized = unitOf(shown, "pct") === "pct";
  const pictures = shown.key === "dpb";
  return (
    <>
      <ModelMenu models={models} shown={shown} episodes={episodes} onChoose={onModel} />
      {shown.bands.length > 1 &&
        shown.bands.map((b) => {
          const tip = `${t(BAND_TIPS[b.id])} ${sizeText(b, l, t)}.`;
          return (
            <Tooltip key={b.id} content={tip}>
              <label className="tm-curve">
                <Tooltip content={tip} hover={false}>
                  <input type="checkbox" data-testid={`timing-curve-${b.id}`} checked={!hidden.includes(b.id)} onChange={() => onToggle(b.id)} />
                </Tooltip>
                <svg width="18" height="8" viewBox="0 0 18 8" aria-hidden="true">
                  <line x1="1" y1="4" x2="17" y2="4" stroke={`var(${BAND_COLORS[b.id]})`} strokeWidth="2" />
                </svg>
                {bandName(b.id, t)}
              </label>
            </Tooltip>
          );
        })}
      <div className="tm-units" role="radiogroup" aria-label={t("timing-unit")}>
        {(["bits", "pct"] as const).map((u) => {
          const off = u === "pct" && !sized;
          return (
            <Tooltip key={u} content={t(off ? "timing-unit-pending-tip" : "timing-unit-tip")}>
              <button
                type="button"
                role="radio"
                aria-checked={actual === u}
                aria-disabled={off || undefined}
                tabIndex={actual === u || off ? 0 : -1}
                onClick={() => {
                  if (!off) onUnit(u);
                }}
                onKeyDown={(e) => {
                  if (!sized || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
                  // Ces flèches changent d'échelle, pas d'image.
                  e.preventDefault();
                  e.stopPropagation();
                  onUnit(u === "bits" ? "pct" : "bits");
                  const other = e.currentTarget.parentElement?.querySelector<HTMLElement>('[role="radio"][tabindex="-1"]');
                  other?.focus();
                }}
              >
                {u === "pct" ? "%" : t(pictures ? "timing-unit-pictures" : "timing-unit-bits")}
              </button>
            </Tooltip>
          );
        })}
      </div>
    </>
  );
}

/** Remplissage dans la fenêtre : celui de la dernière bande en clair, tous dans l'infobulle. */
export function BufferStats({ view, shown, bands, series, unit }: { view: TimingView; shown: BufferModel; bands: readonly Band[]; series: TimingSeries | null; unit: FillUnit }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  if (bands.length === 0) return null;
  const lines = bands.flatMap((b) => {
    const s = seriesOf(series, b.id)?.stats ?? null;
    if (s === null) return [];
    const [min, max] = [fillText(b, s.min, unit, l, t), fillText(b, s.max, unit, l, t)];
    const text =
      b.info.unit === "pictures" && unit === "bits" ? t("timing-fill-pictures", { name: bandName(b.id, t), min, max, n: s.max }) : t("timing-fill", { name: bandName(b.id, t, b.info.sizes_estimated === true), min, max });
    return [[text, ...(s.partial ? [partialWhy(modelGaps(view.unjudged, shown), t)] : [])].join(" · ")];
  });
  const estimated = bands.some((b) => guessed(b.info));
  return (
    <Tooltip content={[...lines.map((x) => `${x}.`), t(estimated ? "timing-fill-estimated-tip" : "timing-fill-tip")].join(" ")}>
      <span className="tm-stats mono" data-testid="timing-fill" tabIndex={0}>
        {lines.at(-1) ?? t(series === null ? "timing-reading" : "timing-stats-none")}
      </span>
    </Tooltip>
  );
}

/** Où en est la passe : pourquoi elle manque, attend ou s'est arrêtée, et le bouton utile. */
function PassLine({ view, analyses, models, card }: { view: TimingView; analyses: Analyses | null; models: readonly BufferModel[]; card: boolean }): JSX.Element {
  const t = useT();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const pass = view.buffers;
  const wait = waitText(view.buffers_wait);
  // `null` : pas encore lu ; ce qui en dépend n'est alors pas affirmé.
  const available = analyses?.analyses.find((a) => a.kind === "buffers")?.available;
  // La passe de cette vidéo, jamais celle d'une autre.
  const mine = analyses?.buffers?.find((x) => x.video === view.video)?.job;
  const job = mine === undefined ? null : (jobs[mine] ?? null);
  const rewritten = view.stale || (pass.type === "failed" && isRewritten(job));
  /** Pas encore demandée au moteur : il attend le mode de décodage. */
  const undecided = pass.type === "waiting" && view.buffers_wait === "decode_mode";
  const changed = pass.type === "done" && view.buffers_rules != null;
  const [why, led] = ((): [string, LedState] => {
    if (rewritten) return [t("timing-buffers-rewritten"), "warn"];
    switch (pass.type) {
      case "waiting":
        return [undecided ? t(wait.id) : behindText(view.buffers_behind, t), "run"];
      case "running":
        return [t("timing-buffers-running", { percent: pass.percent }), "run"];
      case "cancelled":
        return [t(card ? "timing-buffers-cancelled" : "timing-buffers-cancelled-curves", { percent: pass.percent }), "warn"];
      case "failed":
        if (job?.state === "failed" && job.error !== null) {
          return [t("timing-buffers-failed-why", { percent: pass.percent, reason: failureText(new EngineFailure(job.error)).message }), "err"];
        }
        return [t("timing-buffers-failed", { percent: pass.percent }), "err"];
      case "done": {
        const missing = missingText(models, t);
        const none = missing === "" ? t("timing-buffers-none") : t("timing-buffers-none-why", { list: missing });
        return [[...(changed ? [t("timing-buffers-rules")] : []), ...(card ? [none] : [])].join(" "), "info"];
      }
      default:
        if (available === false) return [t("timing-buffers-impossible"), "off"];
        if (view.buffers_wait === "remote_media") return [t("timing-buffers-remote"), "off"];
        return [t(view.buffers_wait === "index_incomplete" ? wait.id : "timing-buffers-off"), "off"];
    }
  })();
  const launch = available === true && !rewritten && (pass.type === "off" ? wait.launch : pass.type === "cancelled" || pass.type === "failed" || undecided || changed);
  const running = job !== null && (job.state === "pending" || job.state === "running") ? job.job : null;
  return (
    <div className={card ? "tm-card" : "tm-note"} data-testid="timing-buffers" data-pass={pass.type}>
      <Led state={led} size={card ? 18 : 12} label={t(LED_LABEL_IDS[led])} />
      <div className={card ? "tm-card-text" : "tm-line"}>
        {pass.type !== "done" && !rewritten && (
          <Tooltip content={t("timing-buffer-tip")}>
            <span className="tm-strong tm-help" tabIndex={0} data-testid="timing-curve-buffer-state">
              {t("timing-buffers-unchecked")}
            </span>
          </Tooltip>
        )}
        {/* Annoncé quand la passe change d'état, pas à chaque pour cent. */}
        <span {...(pass.type === "running" ? {} : { role: "status" })}>{why}</span>
        {pass.type === "running" && (
          <span className="tm-progress" role="progressbar" aria-label={t("status-job-buffers")} aria-valuenow={pass.percent} aria-valuemin={0} aria-valuemax={100}>
            <span style={{ width: `${pass.percent}%` }} />
          </span>
        )}
        {(pass.type === "waiting" || pass.type === "running") && running !== null && <Stop key={running} job={running} tip={t("timing-buffers-stop-tip")} testId="timing-stop-buffers" />}
        {rewritten && <Reopen testId="timing-reopen-buffers" />}
        {launch && <Launch kind="buffers" label={t(pass.type === "off" || undecided ? "timing-buffers-launch" : "timing-buffers-relaunch")} tip={t("timing-buffers-launch-tip")} testId="timing-launch-buffers" />}
      </div>
    </div>
  );
}

/** Place minimale (px) d'une image dans la fenêtre fine : son numéro et son type. */
const PICTURE_PX = 74;

/** Images décodées dans la fenêtre : autant que la place le permet ; un clic y va. */
function Pictures({ series, window, width, onPicture }: { series: TimingSeries; window: Span; width: number; onPicture: (idx: number) => void }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const all = (series.pictures ?? []).filter((p) => p.t >= window[0] && p.t < window[1]);
  if (all.length === 0) return null;
  const fits = Math.max(1, Math.floor((width === 0 ? 1000 : width) / PICTURE_PX));
  const step = Math.ceil(all.length / fits);
  return (
    <div className="tm-pictures" role="group" aria-label={t("timing-fine")}>
      {all.map((p, i) => {
        if (i % step !== 0) return null;
        const tip = t("timing-fine-tip", { n: formatInt(p.decode_idx, l), kind: p.kind, at: timeText(p.t) });
        return (
          <Tooltip key={p.decode_idx} content={step === 1 ? tip : `${tip} ${t("timing-fine-some", { n: step })}`}>
            <button type="button" className="tm-picture mono" data-testid="timing-fine-picture" aria-label={tip} style={{ left: placeOf(p.t, window) }} onClick={() => onPicture(p.decode_idx)}>
              {formatInt(p.decode_idx, l)}
              <span className="tm-kind" data-kind={p.kind}>
                {p.kind}
              </span>
            </button>
          </Tooltip>
        );
      })}
    </div>
  );
}

export function BufferPanel({
  view,
  analyses,
  models,
  shown,
  series,
  unit,
  hidden,
  window,
  width,
  cursor,
  threshold,
  chosen,
  compact,
  onChoose,
  onPicture,
  onPick,
  onZoom,
  onPan,
  onWidth,
}: {
  view: TimingView;
  /** `null` : pas encore lu. */
  analyses: Analyses | null;
  models: readonly BufferModel[];
  /** Modèle montré ; `null` : aucune courbe. */
  shown: BufferModel | null;
  /** Courbes qui couvrent la fenêtre ; `null` : pas encore lues. */
  series: TimingSeries | null;
  unit: FillUnit;
  hidden: TimingState["hidden"];
  window: Span;
  /** Largeur de la zone tracée (px) ; 0 : pas encore mesurée. */
  width: number;
  cursor: number | null;
  threshold: number;
  /** Rang du défaut choisi ; −1 : aucun. */
  chosen: number;
  compact: boolean;
  onChoose: (at: number) => void;
  onPicture: (idx: number) => void;
  onPick: (t: number) => void;
  onZoom: (factor: number, at: number) => void;
  onPan: (delta: number) => void;
  onWidth: (width: number) => void;
}): JSX.Element {
  const t = useT();
  const pass = view.buffers;
  if (shown === null) return <PassLine view={view} analyses={analyses} models={models} card />;
  const [from, to] = window;
  const bands = bandsOf(shown, hidden);
  const over = pass.type !== "running" && pass.type !== "waiting";
  // Ce que le contrôle fini laisse sans jugement : jamais lu comme « tout va bien ».
  const gaps = pass.type === "done" ? gapsText(bufferGaps(view.unjudged), t) : null;
  const breaks = view.breaks.filter((b) => b.at >= from && b.at < to);
  const short = to - from <= TICKS_PER_S;
  const unread = short && over && series !== null && series.pictures == null && series.series.some((s) => s.points.length > 0);
  const undone = over ? t("timing-buffers-undone") : t("timing-buffers-undone-running");
  const actual = unitOf(shown, unit);
  return (
    <div className="tm-graph">
      {(pass.type !== "done" || view.buffers_rules != null || view.stale) && <PassLine view={view} analyses={analyses} models={models} card={false} />}
      {shown.estimated && <EstimateBanner video={view.video} assumptions={shown.bands[0]?.info.assumptions ?? null} />}
      {shown.sizes && (
        <div className="tm-note" role="note" data-testid="timing-sizes-estimated">
          <Led state="info" size={12} label={t(LED_LABEL_IDS.info)} />
          <span>{t("timing-sizes-estimated")}</span>
        </div>
      )}
      {(gaps !== null || !view.rules.buffer) && (
        <div className="tm-note" role="note" data-testid="timing-buffers-gaps">
          <Led state="info" size={12} label={t(LED_LABEL_IDS.info)} />
          <span>{[...(view.rules.buffer ? [] : [t("timing-rules-buffer-off")]), ...(gaps === null ? [] : [t("timing-buffers-gaps", { gaps })])].join(" ")}</span>
        </div>
      )}
      {unread && (
        <div className="tm-na" role="note">
          {t("timing-fine-unread")}
        </div>
      )}
      {bands.length === 0 && <div className="tm-na">{t("timing-buffers-no-band")}</div>}
      <div className="tm-bands">
        {bands.map((b, i) => (
          <BufferBand
            key={b.id}
            band={b}
            series={seriesOf(series, b.id)}
            unit={actual}
            window={window}
            cursor={cursor}
            completeTo={series?.complete_to ?? null}
            undone={i === 0 ? undone : undefined}
            episodes={view.episodes}
            threshold={threshold}
            chosen={chosen}
            breaks={breaks}
            marked={i === 0}
            cpbUnsure={cpbUnsure(models)}
            onChoose={onChoose}
            onPick={onPick}
            onZoom={onZoom}
            onPan={onPan}
            onWidth={onWidth}
          />
        ))}
      </div>
      {bands.length > 0 && short && series !== null && <Pictures series={series} window={window} width={width} onPicture={onPicture} />}
      {bands.length > 0 && <TimeAxis window={window} compact={compact} />}
    </div>
  );
}
