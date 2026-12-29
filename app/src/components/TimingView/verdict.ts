// Ce que l'onglet Timing conclut d'une vidéo : la LED de l'onglet et celle du panneau Défauts viennent d'ici. Jamais
// vert tant qu'une règle, coupée ou non jugée, ou les buffers restent sans jugement.
import type { EpisodeView, Severity, TimingView } from "@contract";
import type { UiLocale } from "../../i18n/locale";
import type { LedState } from "../Led/Led";
import { type Translate, gapsOf, gapsText, notesOf } from "./format";

export const SEVERITY_LEDS: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };

export const worstLed = (list: readonly EpisodeView[]): LedState | null => {
  const found = (["error", "warning", "info"] as const).find((s) => list.some((e) => e.severity === s));
  return found === undefined ? null : SEVERITY_LEDS[found];
};

export function timingLed(view: TimingView): LedState {
  // Un défaut mis en sourdine reste listé, sans accuser le fichier ni le laisser vert.
  const heard = worstLed(view.episodes.filter((e) => e.message !== null));
  if (heard === "err" || heard === "warn") return heard;
  const { timing, buffers, rules } = view;
  if (timing.type === "waiting" || timing.type === "running") return "run";
  if (timing.type !== "done" || (!rules.timing && !rules.buffer)) return "off";
  if (buffers.type === "waiting" || buffers.type === "running") return "run";
  const all = rules.timing && rules.buffer && rules.threshold_ms > 0 && buffers.type === "done" && view.buffers_rules == null && gapsOf(view.unjudged).length === 0;
  return all && view.verdict === "ok" && view.episodes_total === 0 && !view.stale ? "ok" : "info";
}

/** La même conclusion, en texte ; `notes` : ce qui n'est pas jugé sans rien changer au verdict. */
export function summary(view: TimingView, l: UiLocale, t: Translate): { led: LedState; text: string; notes: string[] } {
  const led = timingLed(view);
  if (view.timing.type !== "done") return { led, text: t("timing-pending"), notes: [] };
  const notes = notesOf(view.unjudged, l, t);
  const gaps = gapsText(view.unjudged, t);
  if (view.episodes.length > 0) return { led, text: gaps ?? "", notes };
  const { rules } = view;
  if (!rules.timing && !rules.buffer) return { led, text: t("timing-rules-off"), notes: [] };
  const rest = [
    ...(rules.timing ? [] : [t("timing-rules-timing-off")]),
    ...(rules.buffer ? [] : [t("timing-rules-buffer-off")]),
    ...(rules.threshold_ms === 0 ? [t("timing-threshold-off")] : []),
    // Des règles changées ne se disent que d'un contrôle fini : sinon, il n'a rendu aucun défaut.
    ...(view.buffers.type !== "done" ? [`${t("timing-buffers-unchecked")}.`] : view.buffers_rules != null ? [t("timing-buffers-rules")] : []),
  ];
  const found = ((): string => {
    if (gaps !== null) return t("timing-none-but", { gaps });
    // Sans la passe des buffers, le moteur ne conclut pas : cela ne veut pas dire que rien n'a été jugé, sauf
    // si les règles de timing sont coupées.
    const buffersMissing = rules.timing && (view.buffers.type !== "done" || view.buffers_rules != null || view.stale);
    if (view.verdict !== "ok" && !buffersMissing) return t("timing-none-judged");
    return t(rest.length > 0 || view.stale ? "timing-none" : "timing-none-all");
  })();
  return { led, text: [found, ...rest].join(" "), notes };
}
