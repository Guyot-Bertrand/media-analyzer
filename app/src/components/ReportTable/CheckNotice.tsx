// Ce qui manque au rapport tant que le contrôle de la vidéo n'est pas fait (décision R14 du porteur) : la
// raison et « Lancer le contrôle ». En attente de son tour ou en cours, l'en-tête du rapport le dit déjà.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { EmptyState } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { type CheckView, changedRules, isStale } from "../VideoSheet/check";
import { CheckActions, useCheck, useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";

/** Contrôle arrêté sans être allé au bout, jamais lancé, ou fait avec d'autres règles ; `null` sinon. */
function useStopped(): { check: CheckView; indexEnded: boolean } | null {
  const now = useCheck();
  const settings = useApp((x) => x.settings);
  if (now === null) return null;
  const { type } = now.check.pass;
  return type === "off" || type === "cancelled" || type === "failed" || isStale(now.check, settings) ? now : null;
}

export function CheckNotice(): JSX.Element | null {
  const t = useT();
  const checkText = useCheckText();
  const stopped = useStopped();
  if (stopped === null) return null;
  const { text, led } = checkText(stopped.check, stopped.indexEnded);
  return (
    <div className="rp-check-notice" role="region" aria-label={t("report-check")} data-testid="report-check">
      <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
      <span className="rp-check-title">{t("report-check")}</span>
      <span className="rp-check-text">{text}</span>
      <CheckActions sheet={stopped.check} testId="report-check-launch" />
    </div>
  );
}

/** Rapport vide : « aucun message » n'y vaut « conforme » qu'une fois la vidéo, s'il y en a une, contrôlée et lue. */
export function NoMessage(): JSX.Element {
  const t = useT();
  const sheet = useSheetState();
  const settings = useApp((x) => x.settings);
  const now = useStopped();
  // Des règles seulement coupées depuis : tout a bien été contrôlé.
  const stopped = now !== null && (now.check.pass.type !== "done" || changedRules(now.check, settings).on.length > 0);
  const clean = sheet === null || sheet.video === null || (sheet.latest?.pass.type === "done" && sheet.latest.facts !== "unread");
  return (
    <EmptyState led={!stopped && clean ? "ok" : "info"} title={t("report-empty")} body={t(stopped ? "report-empty-unchecked-body" : "report-empty-body")} live="status" />
  );
}
