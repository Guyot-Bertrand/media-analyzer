// Où en est le contrôle de conformité de la vidéo, en tête de la fiche : pourquoi il manque des verdicts,
// et de quoi y remédier (UI.SHEET.01, décision R14 du porteur). Un contrôle qui attend une demande dit sa
// raison et porte « Lancer le contrôle » ; en cours, sa progression et « Interrompre » ; interrompu ou en
// échec, « Relancer le contrôle ». Fini : rien, sauf si des règles ont été
// activées ou coupées depuis ; un contrôle pas fini le dit aussi.
import type { JSX, RefObject } from "react";
import { useSessionAction } from "../../hooks/useSessionAction";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { EngineFailure } from "../../api/errors";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { useOptionalOpenFlow } from "../OpenDialog/openFlow";
import { useOptionalSettingsFlow } from "../SettingsDialog/settingsFlow";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";
import { type CheckView, canLaunch, isRewritten, changedRules, checkOfJob, isStale, waitOf } from "./check";
import { useSheetState } from "./SheetProvider";
import { FAMILY_TEXTS, type RuleFamily } from "./why";

/** Bouton qui lance le contrôle de la vidéo, et l'échec de sa demande. */
export function LaunchCheck({ again, buttonRef, testId = "sheet-launch" }: { again: boolean; buttonRef?: RefObject<HTMLButtonElement | null>; testId?: string }): JSX.Element {
  const t = useT();
  const client = useClient();
  const session = useApp((s) => s.sessionId);
  const failureText = useFailureText();
  const action = useSessionAction(session);
  const failed = action.state !== null && action.state !== "sent" ? failureText(action.state).message : null;
  return (
    <>
      {failed !== null && (
        <span className="vsh-banner-error" role="alert">
          {failed}
        </span>
      )}
      <Tooltip content={t("sheet-launch-tip")}>
        <button
          type="button"
          ref={buttonRef}
          className="vsh-button vsh-primary"
          data-testid={testId}
          disabled={action.state === "sent"}
          onClick={(e) => {
            // Ce bouton va disparaître : le focus passe à ce qui reste, l'état du contrôle ou la vue.
            if (document.activeElement === e.currentTarget) e.currentTarget.closest<HTMLElement>("[data-check-focus]")?.focus();
            action.run((s) => client.answer("start_analysis", { session: s, kinds: ["syntax"] }));
          }}
        >
          {t(again ? "sheet-relaunch" : "sheet-launch")}
        </button>
      </Tooltip>
    </>
  );
}

/** Règles activées ou coupées depuis le départ du contrôle ; vide : aucune. */
export function useChangedText(): (sheet: CheckView) => string {
  const t = useT();
  const settings = useApp((s) => s.settings);
  return (sheet) => {
    const changed = changedRules(sheet, settings);
    const list = (families: readonly RuleFamily[]): string => families.map((f) => t(FAMILY_TEXTS[f])).join(", ");
    const [on, off] = [list(changed.on), list(changed.off)];
    if (on === "" && off === "") return "";
    const running = sheet.pass.type === "running" || sheet.pass.type === "waiting";
    if (off === "") return t(running ? "sheet-running-stale-on" : "sheet-pass-stale-on", { on });
    if (on === "") return t(running ? "sheet-running-stale-off" : "sheet-pass-stale-off", { off });
    return t(running ? "sheet-running-stale-both" : "sheet-pass-stale-both", { on, off });
  };
}

/** Où en est un contrôle pas fini, et pourquoi ; fini ou non, les règles changées depuis. */
export function useCheckText(): (sheet: CheckView, indexEnded: boolean) => { text: string; led: LedState } {
  const t = useT();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const settings = useApp((s) => s.settings);
  const changedText = useChangedText();
  return (sheet, indexEnded) => {
    const { pass, wait } = sheet;
    const changed = changedText(sheet);
    const and = (text: string): string => (changed === "" ? text : `${text} ${changed}`);
    switch (pass.type) {
      case "off":
        return { text: t(waitOf(wait, settings).id), led: "info" };
      case "waiting":
        return { text: and(t(indexEnded ? "sheet-pass-waiting" : "sheet-pass-waiting-index")), led: "run" };
      case "running":
        return { text: and(t("sheet-pass-running", { percent: pass.percent })), led: "run" };
      case "cancelled":
        return { text: and(t("sheet-pass-cancelled", { percent: pass.percent })), led: "warn" };
      case "failed": {
        const job = syntaxJob(jobs);
        const error = job?.state === "failed" ? job.error : null;
        const text =
          error === null
            ? t("sheet-pass-failed", { percent: pass.percent })
            : t("sheet-pass-failed-why", { percent: pass.percent, reason: failureText(new EngineFailure(error)).message });
        return { text: and(text), led: "err" };
      }
      case "done":
        return { text: changed, led: changed === "" ? "ok" : "info" };
    }
  };
}

/**
 * État du contrôle de la vidéo courante, le même pour le rapport, la barre d'état et la vue brute : celui de la
 * fiche ; sans fiche (aucun paramètre lisible, lecture en échec), celui de sa tâche. `null` : pas de vidéo, ou
 * pas encore connu.
 */
export function useCheck(): { check: CheckView; indexEnded: boolean } | null {
  const s = useSheetState();
  const settings = useApp((x) => x.settings);
  const job = useApp((x) => syntaxJob(x.jobs));
  if (s === null || s.session === null || s.video === null) return null;
  if (s.latest !== null) return { check: s.latest, indexEnded: s.indexEnded };
  if (s.error === null && !(s.sequencesFinal && s.sequences?.length === 0)) return null;
  // Index arrêté : le moteur refuserait la demande.
  if (job === null && s.indexEnded && !s.indexComplete) return { check: { pass: { type: "off" }, wait: "index_incomplete" }, indexEnded: true };
  return { check: checkOfJob(job, settings), indexEnded: s.indexEnded };
}

/** Ce qui remédie à un contrôle pas fait : le lancer, ou ouvrir les réglages si toutes ses règles sont coupées. */
export function CheckActions({
  sheet,
  launchRef,
  testId,
}: {
  sheet: CheckView;
  launchRef?: RefObject<HTMLButtonElement | null>;
  testId?: string;
}): JSX.Element {
  const t = useT();
  const settings = useApp((s) => s.settings);
  const flow = useOptionalSettingsFlow();
  const opening = useOptionalOpenFlow();
  const job = useApp((s) => syntaxJob(s.jobs));
  const path = useApp((s) => s.session?.file?.path ?? "");
  const launch = canLaunch(sheet, settings, job);
  return (
    <>
      {sheet.pass.type === "failed" && isRewritten(job) && opening !== null && path !== "" && (
        <Tooltip content={t("sheet-reopen-tip")}>
          <button type="button" className="vsh-button vsh-primary" data-testid="sheet-reopen" onClick={() => (/^https?:\/\//i.test(path) ? opening.openUrl(path) : opening.open(path))}>
            {t("sheet-reopen")}
          </button>
        </Tooltip>
      )}
      {launch && (
        <LaunchCheck again={sheet.pass.type !== "off"} {...(launchRef === undefined ? {} : { buttonRef: launchRef })} {...(testId === undefined ? {} : { testId })} />
      )}
      {sheet.pass.type === "off" && sheet.wait === "no_rule" && !launch && flow !== null && (
        <Tooltip content={t("sheet-open-settings-tip")}>
          <button type="button" className="vsh-button" onClick={() => flow.openSettings("conformance")}>
            {t("sheet-open-settings")}
          </button>
        </Tooltip>
      )}
    </>
  );
}

export function SheetBanner({
  sheet,
  indexEnded,
  launchRef,
}: {
  sheet: CheckView;
  indexEnded: boolean;
  launchRef?: RefObject<HTMLButtonElement | null>;
}): JSX.Element | null {
  const t = useT();
  const client = useClient();
  const failureText = useFailureText();
  const jobs = useApp((s) => s.jobs);
  const session = useApp((s) => s.sessionId);
  const checkText = useCheckText();
  const stop = useSessionAction(session);
  const settings = useApp((s) => s.settings);
  const { pass } = sheet;
  if (pass.type === "done" && !isStale(sheet, settings)) return null;

  const job = syntaxJob(jobs);
  const { text, led } = checkText(sheet, indexEnded);
  const stopError = stop.state !== null && stop.state !== "sent" ? failureText(stop.state).message : null;
  const running = pass.type === "running" && job !== null && job.state === "running" ? job.job : null;
  return (
    <div className="vsh-banner" role="region" tabIndex={-1} data-check-focus aria-label={t("sheet-banner")} data-testid="sheet-banner" data-pass={pass.type}>
      <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
      {/* Annoncé quand le contrôle change d'état, pas à chaque pour cent. */}
      <span className="vsh-banner-text" {...(pass.type === "running" ? {} : { role: "status" })}>
        {text}
      </span>
      {pass.type === "running" && (
        <span className="vsh-progress" role="progressbar" aria-label={t("sheet-banner")} aria-valuenow={pass.percent} aria-valuemin={0} aria-valuemax={100}>
          <span className="vsh-progress-fill" style={{ width: `${pass.percent}%` }} />
        </span>
      )}
      {stopError !== null && (
        <span className="vsh-banner-error" role="alert">
          {stopError}
        </span>
      )}
      {running !== null && (
        <Tooltip content={t("sheet-stop-tip")}>
          <button type="button" className="vsh-button" disabled={stop.state === "sent"} onClick={() => stop.run((s) => client.call("cancel_job", { session: s, job: running }))}>
            {t("sheet-stop")}
          </button>
        </Tooltip>
      )}
      <CheckActions sheet={sheet} {...(launchRef === undefined ? {} : { launchRef })} />
    </div>
  );
}
