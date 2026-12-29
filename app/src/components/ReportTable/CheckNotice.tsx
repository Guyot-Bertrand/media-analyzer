// Ce qui manque au rapport tant que le contrôle de conformité n'est pas allé au bout (décision R14 du porteur) :
// la raison et « Lancer le contrôle ». Vaut pour la vidéo choisie, puis pour les autres vidéos si la passe s'est
// arrêtée avant elles. En attente de son tour ou en cours, l'en-tête du rapport le dit déjà.
import type { JSX } from "react";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { EmptyState } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { useTimingView } from "../TimingView/useTiming";
import { leftText, timingLed } from "../TimingView/verdict";
import { type CheckView, allJudged, changedRules, checkOfJob, gapsOf, isJudged, isRewritten, isStale } from "../VideoSheet/check";
import { CheckActions, useCheck, useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";
import { gapsText } from "../VideoSheet/why";

interface Stopped {
  check: CheckView;
  indexEnded: boolean;
  /** La vidéo choisie est faite, d'autres non : combien le sont. */
  others: { done: number; total: number } | null;
}

/** Contrôle arrêté sans être allé au bout, jamais lancé, ou fait avec d'autres règles ; `null` sinon. */
function useStopped(): Stopped | null {
  const now = useCheck();
  const settings = useApp((x) => x.settings);
  const job = useApp((x) => syntaxJob(x.jobs));
  const total = useApp((x) => x.session?.file?.videos.length ?? 0);
  const checks = useSheetState()?.checks ?? null;
  if (now === null) return null;
  const { type } = now.check.pass;
  if (type === "off" || type === "cancelled" || type === "failed" || isStale(now.check, settings)) return { ...now, others: null };
  if (type !== "done" || total < 2 || (job?.state !== "cancelled" && job?.state !== "failed")) return null;
  const done = checks?.filter((c) => c.pass.type === "done").length ?? 1;
  return done === total ? null : { check: checkOfJob(job, settings), indexEnded: now.indexEnded, others: { done, total } };
}

export function CheckNotice(): JSX.Element | null {
  const t = useT();
  const checkText = useCheckText();
  const stopped = useStopped();
  if (stopped === null) return null;
  const { text, led } = checkText(stopped.check, stopped.indexEnded);
  const { others } = stopped;
  const said =
    others === null
      ? text
      : stopped.check.pass.type === "failed"
        ? `${text} ${t("report-check-others", others)}`
        : t("report-check-others-cancelled", others);
  return (
    <div className="rp-check-notice" role="region" aria-label={t("report-check")} data-testid="report-check">
      <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
      <span className="rp-check-title">{t("report-check")}</span>
      <span className="rp-check-text">{said}</span>
      <CheckActions sheet={stopped.check} testId="report-check-launch" />
    </div>
  );
}

/**
 * Ce que l'analyse de timing et la passe des buffers laissent sans jugement ; `null` : rien. La passe ne suit que la
 * vidéo choisie : avec plusieurs, les autres ne sont jamais tenues pour jugées. Lire `timing_view` lance l'analyse qui
 * attend une demande : elle n'est lue que si celle de cette vidéo est déjà demandée (`Analyses::timings`).
 */
function useTimingGap(several: boolean): { clean: boolean; text: string | null } {
  const t = useT();
  const session = useApp((x) => (x.session?.state === "ready" ? x.sessionId : null));
  const videos = useApp((x) => x.session?.file?.videos.length ?? 0);
  const video = useApp((x) => x.selection.video ?? x.current?.video ?? null);
  const analyses = useAnalyses(session);
  const mine = analyses?.timings?.find((x) => x.video === video)?.job;
  const rewritten = useApp((x) => mine !== undefined && isRewritten(x.jobs[mine] ?? null));
  const { view } = useTimingView(session, mine === undefined ? null : video, { progress: false });
  if (videos === 0) return { clean: true, text: null };
  const one = several ? [t("report-empty-timing-one")] : [];
  if (analyses !== null && mine === undefined) {
    const wait = analyses.analyses.find((a) => a.kind === "timing")?.wait;
    return { clean: false, text: [t(wait === "index_incomplete" ? "report-timing-index" : "report-timing-off"), ...one].join(" ") };
  }
  if (view === null) return { clean: false, text: null };
  const clean = timingLed(view) === "ok";
  const said = [...(clean ? [] : [leftText(view, view.stale || rewritten, t)]), ...one].filter((x) => x !== "");
  return { clean: clean && !several, text: said.length === 0 ? null : said.join(" ") };
}

/** Rapport vide : « aucun message » n'y vaut « conforme » qu'une fois toutes les vidéos contrôlées, lues et jugées en entier. */
export function NoMessage(): JSX.Element {
  const t = useT();
  const sheet = useSheetState();
  const settings = useApp((x) => x.settings);
  const several = useApp((x) => (x.session?.file?.videos.length ?? 0) > 1);
  const now = useStopped();
  const timing = useTimingGap(several);
  // Des règles seulement coupées depuis : tout a bien été contrôlé.
  const stopped = now !== null && (now.check.pass.type !== "done" || changedRules(now.check, settings).on.length > 0);
  const latest = sheet?.latest ?? null;
  const clean = sheet === null || sheet.video === null || (latest !== null && isJudged(latest) && (!several || allJudged(sheet.checks)));
  const gaps = gapsText([...(latest === null ? [] : gapsOf(latest)), ...(sheet?.checks ?? []).flatMap((c) => c.unjudged ?? [])], t);
  const body = [t(stopped ? "report-empty-unchecked-body" : "report-empty-body"), ...(gaps === null ? [] : [t("report-empty-gaps", { gaps })]), ...(timing.text === null ? [] : [timing.text])];
  return <EmptyState led={!stopped && clean && timing.clean ? "ok" : "info"} title={t("report-empty")} body={body.join(" ")} live="status" />;
}
