// Onglet Timing (TimingView.dc.html, UI.TIMING.01) : trois panneaux empilés sur un axe de temps commun, Dérive,
// Buffer et Défauts. La fenêtre et le défaut choisi sont dans le magasin, propres à la vidéo ; le curseur est
// l'image courante de l'application. Les panneaux ouverts dépendent de la fenêtre tant que l'utilisateur n'a rien
// choisi : un défaut n'est jamais enregistré comme un choix.
import type { CurveName, EpisodeView, PictureTiming, SessionId, StructureNode, TimingReason, TimingSeries } from "@contract";
import { useEffect, useMemo, useRef, useState, type JSX } from "react";
import type { EngineClient } from "../../api/client";
import { asFailure } from "../../api/errors";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useFrameItem } from "../../hooks/useFrameItem";
import { useLow } from "../../hooks/useLow";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatDecimal, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { type AppState, type EpisodeRef, type TimingPanel, type TimingPlace, timingOf } from "../../store/app";
import { useApp, useAppStore, useClient } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { revealSeq } from "../ReportTable/reveal";
import { goToDecode } from "../SegmentsView/format";
import { Tooltip } from "../Tooltip/Tooltip";
import { BufferPanel, BufferStats, BufferTools, bandsOf, unitOf } from "./BufferPanel";
import { DefectList } from "./DefectList";
import { DriftPanel, DriftStats, DriftTools } from "./DriftPanel";
import { Panel } from "./Panel";
import { PassBanner } from "./PassBanner";
import { TIMING_SHORTCUTS, Toolbar, type Readout } from "./Toolbar";
import { type Knot, type Span, TICKS_PER_S, centreSpan, episodeSpan, knotsOf, overlaps, panSpan, periodAt, pictureAt, timeOf, valueAt, zoomSpan } from "./axis";
import { bandName, fillAt, fillText, isOf, modelFor, modelsOf, shownModel } from "./buffers";
import { aboutText, episodeTitle, gapText, isDrift, msText, timeText, whyText } from "./format";
import { useTimingCurves, useTimingPicture, useTimingView } from "./useTiming";
import { summary, worstLed } from "./verdict";
import "./TimingView.css";

const PANELS: readonly TimingPanel[] = ["drift", "buffer", "defects"];

const covers = (s: TimingSeries | null, [from, to]: Span): boolean => s !== null && s.from <= from && s.to >= to;

export function TimingView({ root, compact = false }: { root: StructureNode | null; compact?: boolean }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const store = useAppStore();
  const client = useClient();
  const failureText = useFailureText();
  const low = useLow();
  const session = useApp((s) => (s.session?.state === "ready" ? s.sessionId : null));
  const video = useApp((s) => s.selection.video);
  const current = useApp((s) => s.current);
  const timing = useApp((s) => s.timing);
  const settings = useApp((s) => s.settings);
  const place = timingOf({ timing }, session, video);
  const keep = (change: Partial<TimingPlace>): void => {
    if (session !== null && video !== null) store.getState().keepTiming(session, video, change);
  };
  const choose: AppState["chooseTiming"] = (change) => store.getState().chooseTiming(change);

  const { view, error, retry } = useTimingView(session, video, { opened: true });
  const analyses = useAnalyses(session);
  const [width, setWidth] = useState(0);
  const duration = Math.max(1, view?.duration ?? 1);
  const started = view !== null && view.timing.type !== "off" && view.timing.type !== "waiting";
  const models = useMemo(() => (view === null ? [] : modelsOf(view)), [view]);
  const shown = shownModel(models, place.model, view?.episodes ?? []);
  // Sans durée, une lecture ne rendrait que la première image.
  const sized = (view?.duration ?? 0) > 0;
  const { drift: curves, buffer: fills } = useTimingCurves({
    session,
    video,
    audio: place.audio,
    drift: started && sized,
    buffer: shown !== null && sized ? { curves: shown.bands.map((b) => b.id), cpb: shown.bands[0]?.info.cpb ?? null } : null,
    duration,
    window: place.window,
    // Un point par pixel, par paliers : redimensionner ne relit pas à chaque pixel.
    points: width === 0 ? 1000 : Math.min(4000, Math.max(200, Math.ceil(width / 200) * 200)),
  });
  const span: Span = place.window ?? [0, duration];
  const series = place.window !== null && covers(curves.detail, span) ? curves.detail : curves.whole;
  const fill = place.window !== null && covers(fills.detail, span) ? fills.detail : fills.whole;

  // Image courante : son rang de décodage, puis son instant sur l'axe.
  const presIdx = current !== null && current.video === video ? current.presIdx : null;
  const { item } = useFrameItem(session !== null && video !== null ? { session, video } : null, presIdx);
  const idx = item?.decode_idx ?? null;
  const knots: Knot[] = useMemo(
    () => {
      if (view === null) return [];
      const own = [...(curves.whole?.series ?? []), ...(curves.detail?.series ?? [])];
      // Sans dérive (ES brut), les tranches d'un buffer situent les images.
      return knotsOf(own.some((s) => s.points.length > 0) ? own : (fills.whole?.series ?? []), view.breaks);
    },
    [curves.whole, curves.detail, fills.whole, view],
  );
  const reached = view?.timing.type === "done" || (idx !== null && idx <= (knots.at(-1)?.idx ?? -1));
  const { picture: own, pending } = useTimingPicture(session, video, idx);
  /** Sa place dans une fenêtre fine n'est pas un instant lu. */
  const unread = item?.lost !== undefined || undated(own);
  /** Instant exact, s'il est connu ; sinon celui que donnent les tranches, à l'une d'elles près. */
  const exact = own?.at ?? (unread ? undefined : fill?.pictures?.find((p) => p.decode_idx === idx)?.t) ?? null;
  const cursor = exact ?? (idx !== null && reached ? timeOf(knots, idx, duration) : null);

  // Un défaut demandé par une autre vue se centre une fois connu ; sinon la fenêtre suit l'image courante, une fois
  // par changement d'image.
  const episodes = view?.episodes ?? [];
  const same = (e: EpisodeView, r: { id: string; first_idx: number }): boolean => e.id === r.id && e.first_idx === r.first_idx;
  const chosen = ((): number => {
    const r = place.episode;
    if (r === null) return -1;
    let nth = r.nth ?? 0;
    return episodes.findIndex((e) => same(e, r) && nth-- === 0);
  })();
  const target = episodes[chosen];
  /** Modèle qui montre ce défaut, si celui de l'écran ne le montre pas. */
  const modelOf = (e: EpisodeView): Partial<TimingPlace> => {
    const model = modelFor(e, models, shown);
    return model === null ? {} : { model };
  };
  const settled = view?.timing.type === "done";
  useEffect(() => {
    if (!place.reveal) return;
    if (target !== undefined) keep({ window: whole(episodeSpan(target, duration), duration), reveal: false, followed: presIdx, ...modelOf(target) });
    else if (settled) keep({ reveal: false });
  }, [place.reveal, target, settled]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (cursor === null || pending || presIdx === null || place.reveal || place.followed === presIdx) return;
    const out = place.window !== null && (cursor < place.window[0] || cursor >= place.window[1]);
    keep({ followed: presIdx, ...(out ? { window: centreSpan(span, cursor, duration) } : {}) });
  }, [cursor, pending, presIdx, place.reveal, place.followed]); // eslint-disable-line react-hooks/exhaustive-deps

  /** Échec d'une action de la vue, propre à la vidéo. */
  const owner = `${session} ${video}`;
  const [failure, setFailure] = useState<{ owner: string; text: string } | null>(null);
  const say = (text: string | null): void => setFailure(text === null ? null : { owner, text });

  // Gestes répétés (molette, glisser) : toujours depuis la fenêtre du magasin, jamais celle du dernier rendu.
  const now = (): Span => timingOf(store.getState(), session, video).window ?? [0, duration];
  /** Fenêtre choisie par l'utilisateur : une image courante lue juste après ne la déplace pas. */
  const show = (w: Span | null, more: Partial<TimingPlace> = {}): void => keep({ window: w === null ? null : whole(w, duration), followed: presIdx, ...more });
  const zoom = (factor: number, at?: number): void => {
    const w = now();
    const middle = cursor !== null && cursor >= w[0] && cursor < w[1] ? cursor : (w[0] + w[1]) / 2;
    show(zoomSpan(w, factor, at ?? middle, duration));
  };
  const pan = (delta: number): void => show(panSpan(now(), delta, duration));
  const goTo = (decodeIdx: number): void => {
    if (session === null) return;
    say(null);
    goToDecode(client, store, session, decodeIdx).catch((e: unknown) => say(failureText(asFailure(e)).message));
  };
  const picked = useRef(0);
  const pick = (at: number): void => {
    // Au-delà des courbes lues, aucune image n'est située : une image fausse serait pire que rien.
    if (at > Math.max(curves.whole?.to ?? -1, curves.detail?.to ?? -1, fills.whole?.to ?? -1)) return;
    const t = Math.min(Math.max(0, at), duration);
    const guess = pictureAt(knots, t);
    if (guess === null || session === null || video === null) return;
    const mine = ++picked.current;
    nearest(client, { session, video }, knots, t, guess).then((to) => {
      // Un clic plus récent, une autre vidéo ou une autre session l'emporte.
      const now = store.getState();
      if (picked.current === mine && now.sessionId === session && now.selection.video === video) goTo(to);
    }, () => undefined);
  };
  const refOf = (e: EpisodeView, at: number): EpisodeRef => {
    const nth = episodes.slice(0, at).filter((x) => same(x, e)).length;
    return { id: e.id, first_idx: e.first_idx, ...(nth === 0 ? {} : { nth }) };
  };
  const select = (at: number): void => {
    const e = episodes[at];
    if (e === undefined) return;
    const w = now();
    // Hors de la fenêtre : elle y va, au même zoom.
    const middle = Math.min((e.start + e.end) / 2, e.start + (w[1] - w[0]) / 2);
    if (overlaps(e, w)) keep({ episode: refOf(e, at), ...modelOf(e) });
    else show(centreSpan(w, middle, duration), { episode: refOf(e, at), ...modelOf(e) });
  };
  const graph = (at: number): void => {
    const e = episodes[at];
    if (e !== undefined) show(episodeSpan(e, duration), { episode: refOf(e, at), ...modelOf(e) });
  };
  const message = (seq: number): void => {
    if (session === null) return;
    say(null);
    revealSeq(client, store, session, seq).then(
      (found) => {
        if (!found) say(t("timing-message-gone"));
      },
      (e: unknown) => say(failureText(asFailure(e)).message),
    );
  };
  useShortcuts([
    ...[TIMING_SHORTCUTS.zoomIn, TIMING_SHORTCUTS.zoomInShift, TIMING_SHORTCUTS.zoomInEquals].map((keys) => ({ keys, enabled: () => view !== null, run: () => zoom(0.5) })),
    { keys: TIMING_SHORTCUTS.zoomOut, enabled: () => view !== null, run: () => zoom(2) },
    { keys: TIMING_SHORTCUTS.all, enabled: () => view !== null, run: () => show(null) },
  ]);

  if (session === null || video === null) {
    return (
      <div className="tm" data-testid="timing-view" data-video="">
        <div className="tm-card">
          <Led state="off" size={18} label={t(LED_LABEL_IDS.off)} />
          <div className="tm-card-text">
            <span className="tm-strong">{t("timing-no-video")}</span>
            <span>{t("timing-no-video-body")}</span>
          </div>
        </div>
      </div>
    );
  }

  // Panneaux : le choix de l'utilisateur, sinon tous, la liste repliée dans une fenêtre basse.
  const byDefault: Record<TimingPanel, boolean> = { drift: true, buffer: true, defects: !low };
  const wants = (id: TimingPanel): boolean => timing.open[id] ?? byDefault[id];
  const isOpen = (id: TimingPanel): boolean => (timing.maximized === null ? wants(id) : timing.maximized === id);
  const foldPanel = (id: TimingPanel): void => {
    const to = !isOpen(id);
    choose({ maximized: null, ...(wants(id) === to ? {} : { open: { ...timing.open, [id]: to } }) });
  };
  const frame = (id: TimingPanel) => ({
    id,
    open: isOpen(id),
    maximized: timing.maximized === id,
    onFold: () => foldPanel(id),
    onMaximize: () => choose({ maximized: timing.maximized === id ? null : id }),
  });

  const threshold = settings?.timing?.drift_threshold_ms ?? view?.rules.threshold_ms ?? 0;
  const readout = ((): Readout => {
    const parts: string[] = [];
    const tips = [t("timing-status-tip")];
    if (exact !== null) parts.push(timeText(exact));
    else if (cursor !== null) {
      parts.push(aboutText(cursor));
      if (!pending) tips.push(t("timing-read-about"));
    }
    if (presIdx !== null && idx !== null) parts.push(t(compact ? "timing-read-picture-short" : "timing-read-picture", { n: formatInt(presIdx, l), d: formatInt(idx, l) }));
    if (own !== null) {
      if (own.margin !== null) parts.push(t("timing-read-margin", { v: msText(own.margin, l) }));
      else if (view?.curves.find((c) => c.id === "margin")?.available === true) parts.push(t("timing-read-no-margin"));
      if (own.margin_reason !== null) tips.push(t(own.margin === null ? "timing-read-why" : "timing-read-unsure", { why: whyText(own.margin_reason, t) }));
    }
    // Cadence et audio/vidéo : du point qui contient l'image, au plus près du zoom ; jamais de celui qu'une rupture
    // partage, où la valeur peut être de l'autre côté.
    let broken = false;
    for (const [id, text] of [["cadence", "timing-read-cadence"], ["av", "timing-read-av"]] as const) {
      const of = (s: TimingSeries | null) => (idx === null || s === null || cursor === null || cursor < s.from || cursor >= s.to ? null : valueAt(s.series.find((x) => x.curve === id)?.points ?? [], idx, cursor));
      const v = of(curves.detail) ?? of(curves.whole);
      broken ||= v === "broken";
      if (v === null || v === "broken") continue;
      const [a, b] = [gapText(v[0], l), gapText(v[1], l)];
      parts.push(t(text, { v: a === b ? a : t("timing-read-range", { min: a, max: b }) }));
    }
    if (broken) tips.push(t("timing-read-broken"));
    // Remplissage de la dernière bande montrée : le plus près du décodeur.
    const band = shown === null ? undefined : bandsOf(shown, timing.hidden).at(-1);
    const filled = band === undefined || cursor === null ? undefined : fill?.series.find((x) => x.curve === band.id);
    if (shown !== null && band !== undefined && filled !== undefined && cursor !== null && !(fill?.complete_to != null && cursor >= fill.complete_to)) {
      const v = fillAt(filled.points, filled.exact === true, cursor);
      if (v !== null) {
        const [a, b] = v.map((x) => fillText(band, x, unitOf(shown, timing.unit), l, t));
        const text = a === b ? (a ?? "") : t("timing-read-range", { min: a ?? "", max: b ?? "" });
        parts.push(t("timing-read-fill", { name: bandName(band.id, t, shown.sizes), v: text }));
        tips.push(t(shown.estimated ? "timing-read-fill-estimated" : shown.sizes ? "timing-sizes-estimated" : "timing-read-fill-tip"));
      }
    }
    return { text: parts.length === 0 ? t("timing-read-none") : parts.join(" · "), tip: tips.join(" ") };
  })();

  const total = view?.episodes_total ?? 0;
  const concluded = view === null ? null : summary(view, l, t);
  const conclusion = ((): string => {
    if (target !== undefined && !isOpen("defects")) return episodeTitle(target, threshold, t);
    // Dépliée et vide, la liste le dit elle-même.
    return total > 0 || !isOpen("defects") ? (concluded?.text ?? "") : "";
  })();
  return (
    <div className="tm" data-testid="timing-view" data-video={video} data-compact={compact || undefined} data-timing-focus tabIndex={-1}>
      <Toolbar
        root={root}
        video={video}
        audio={view?.audio ?? []}
        onAudio={(audio) => keep({ audio })}
        window={place.window}
        onZoom={zoom}
        onAll={() => show(null)}
        defects={{ at: chosen, listed: episodes.length, total }}
        onDefect={select}
        readout={readout}
      />
      {view !== null && error !== null && (
        <div className="tm-note" data-testid="timing-reread">
          <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
          <span role="status">{t("timing-reread", { reason: failureText(error).message })}</span>
          <Tooltip content={t("view-retry-tip")}>
            <button type="button" className="tm-button" onClick={retry}>
              {t("action-retry")}
            </button>
          </Tooltip>
        </div>
      )}
      {view !== null && <PassBanner view={view} analyses={analyses} />}
      {view !== null && (view.no_access === true || view.first_access != null) && (
        <div className="tm-note" data-testid="timing-access">
          <Led state="info" size={12} label={t(LED_LABEL_IDS.info)} />
          <span>{view.no_access === true ? t("timing-no-access") : t("timing-first-access", { s: formatDecimal((view.first_access ?? 0) / TICKS_PER_S, 1, l) })}</span>
        </div>
      )}
      <div className="tm-panels">
        {PANELS.map((id) => {
          if (id === "drift") {
            return (
              <Panel
                key={id}
                {...frame(id)}
                title={t("timing-drift")}
                tip={t("timing-drift-tip")}
                led={worstLed(episodes.filter(isDrift))}
                tools={view !== null && <DriftTools view={view} hidden={timing.hidden} onToggle={(c) => choose({ hidden: toggled(timing.hidden, c) })} />}
                stats={view !== null && <DriftStats view={view} series={curves.current ? (place.window === null ? curves.whole : curves.detail) : null} hidden={timing.hidden} />}
              >
                {/* Autre vidéo en lecture : les panneaux restent, avec leur état et le focus. */}
                {view === null ? (
                  error === null ? (
                    <LoadingState />
                  ) : (
                    <ViewError error={error} onRetry={retry} />
                  )
                ) : curves.error !== null ? (
                  <ViewError error={curves.error} onRetry={curves.retry} />
                ) : (
                  <DriftPanel
                    view={view}
                    series={series}
                    window={span}
                    cursor={cursor}
                    threshold={threshold}
                    hidden={timing.hidden}
                    chosen={chosen}
                    compact={compact}
                    onPick={pick}
                    onZoom={zoom}
                    onPan={pan}
                    onWidth={setWidth}
                  />
                )}
              </Panel>
            );
          }
          if (id === "buffer") {
            return (
              <Panel
                key={id}
                {...frame(id)}
                title={t("timing-buffer")}
                tip={t("timing-buffer-tip")}
                led={worstLed(episodes.filter((e) => models.some((m) => isOf(e, m))))}
                tools={
                  shown !== null && (
                    <BufferTools
                      models={models}
                      shown={shown}
                      episodes={episodes}
                      hidden={timing.hidden}
                      unit={timing.unit}
                      onModel={(model) => keep({ model })}
                      onToggle={(c) => choose({ hidden: toggled(timing.hidden, c) })}
                      onUnit={(unit) => choose({ unit })}
                    />
                  )
                }
                stats={
                  view !== null &&
                  shown !== null && (
                    <BufferStats view={view} shown={shown} bands={bandsOf(shown, timing.hidden)} series={fills.current ? (place.window === null ? fills.whole : fills.detail) : null} unit={unitOf(shown, timing.unit)} />
                  )
                }
              >
                {view !== null &&
                  (fills.error !== null ? (
                    <ViewError error={fills.error} onRetry={fills.retry} />
                  ) : (
                    <BufferPanel
                      view={view}
                      analyses={analyses}
                      models={models}
                      shown={shown}
                      series={fill}
                      unit={timing.unit}
                      hidden={timing.hidden}
                      window={span}
                      width={width}
                      cursor={cursor}
                      threshold={view.rules.threshold_ms}
                      chosen={chosen}
                      compact={compact}
                      onChoose={select}
                      onPicture={goTo}
                      onPick={pick}
                      onZoom={zoom}
                      onPan={pan}
                      onWidth={setWidth}
                    />
                  ))}
              </Panel>
            );
          }
          return (
            <Panel
              key={id}
              {...frame(id)}
              title={settled ? t("timing-defects-count", { count: formatInt(total, l) }) : t("timing-defects")}
              tip={t("timing-defects-tip")}
              led={concluded?.led ?? null}
              stats={
                conclusion !== "" && (
                  <Tooltip content={[conclusion, ...(concluded?.notes ?? [])].join(" ")}>
                    <span className="tm-conclusion" data-testid="timing-conclusion" tabIndex={0}>
                      {conclusion}
                    </span>
                  </Tooltip>
                )
              }
            >
              {view !== null && concluded !== null && (
                <DefectList
                  owner={owner}
                  episodes={episodes}
                  total={total}
                  groups={view.groups ?? []}
                  chosen={chosen}
                  threshold={view.rules.threshold_ms}
                  compact={compact}
                  empty={
                    <div className="tm-empty">
                      <Led state={concluded.led} size={12} label={t(LED_LABEL_IDS[concluded.led])} />
                      <span>{concluded.text}</span>
                    </div>
                  }
                  notes={concluded.notes}
                  notice={failure?.owner === owner ? failure.text : null}
                  onChoose={select}
                  onGraph={graph}
                  onPicture={(e) => goTo(e.worst_idx)}
                  onMessage={message}
                />
              )}
            </Panel>
          );
        })}
      </div>
    </div>
  );
}

/** Estimations au plus pour situer un clic. */
const PICK_READS = 4;
/** Images perdues passées au plus, de chaque côté d'une estimation. */
const PICK_SKIPS = 32;

/** Image sans horodatage lu, perdue ou reçue sans PTS : elle n'a pas d'instant à elle. */
const undated = (p: PictureTiming | null): boolean => p !== null && p.at === undefined && p.dts === null;
const LOST: readonly (TimingReason | null)[] = ["start_lost", "capture_start", "before_pmt", "near_pmt"];
/** Image perdue, sans horodatage lu. */
const lostUndated = (p: PictureTiming | null): boolean => undated(p) && LOST.includes(p?.margin_reason ?? null);

/**
 * Image la plus proche de l'instant `t` : les tranches en donnent une à quelques images près, l'instant exact de
 * celle-ci la corrige. Sans lui (analyse en cours), la première estimation. Une image perdue est remplacée par la plus
 * proche qui soit reçue, d'un côté ou de l'autre ; une image reçue sans horodatage est gardée.
 */
async function nearest(client: EngineClient, of: { session: SessionId; video: number }, knots: readonly Knot[], t: number, guess: number): Promise<number> {
  const read = (idx: number): Promise<PictureTiming | null> => client.query("timing_picture", { ...of, decode_idx: idx }).catch(() => null);
  /** Image reçue la plus proche de `idx` ; `null` : aucune à portée. */
  const beside = async (idx: number): Promise<{ idx: number; read: PictureTiming } | null> => {
    let sides = [1, -1];
    for (let d = 1; d <= PICK_SKIPS && sides.length > 0; d++) {
      const found = await Promise.all(sides.map(async (side) => ({ side, idx: idx + side * d, read: idx + side * d < 0 ? null : await read(idx + side * d) })));
      for (const f of found) if (f.read !== null && !lostUndated(f.read)) return { idx: f.idx, read: f.read };
      // Bout de la vidéo : ce côté est fini.
      sides = found.filter((f) => f.read !== null).map((f) => f.side);
    }
    return null;
  };
  let best = { idx: guess, off: Infinity };
  const seen = new Set<number>();
  for (let next = guess; seen.size < PICK_READS && !seen.has(next); ) {
    seen.add(next);
    let own = { idx: next, read: await read(next) };
    if (lostUndated(own.read)) {
      const near = await beside(next);
      // Trop d'images perdues autour : l'estimation, déjà corrigée s'il y a lieu, reste la plus proche connue.
      if (near === null) return next;
      own = near;
    }
    // Reçue, mais sans instant pour corriger l'estimation : celle-ci tient.
    if (undated(own.read)) return own.idx;
    const period = periodAt(knots, own.idx);
    if (own.read?.at === undefined || period === null) {
      if (best.off === Infinity) best.idx = own.idx;
      break;
    }
    const off = t - own.read.at;
    if (Math.abs(off) < best.off) best = { idx: own.idx, off: Math.abs(off) };
    next = Math.max(0, own.idx + Math.round(off / period));
  }
  return best.idx;
}

const toggled = (list: readonly CurveName[], id: CurveName): CurveName[] => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);

/** Fenêtre qui couvre tout le fichier : `null`, pour qu'elle le couvre encore s'il s'allonge. */
const whole = (span: Span, duration: number): Span | null => (span[0] <= 0 && span[1] >= duration ? null : span);
