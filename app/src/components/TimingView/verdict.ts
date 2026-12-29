// Ce que l'onglet Timing conclut d'une vidéo : la LED de l'onglet et celle du panneau Défauts viennent d'ici. Jamais
// vert tant qu'une règle, coupée ou non jugée, ou les buffers restent sans jugement.
import type { EpisodeView, Severity, TimingReason, TimingView } from "@contract";
import type { UiLocale } from "../../i18n/locale";
import type { LedState } from "../Led/Led";
import { modelsOf } from "./buffers";
import { type Translate, gapsOf, gapsText, notesOf, whyText } from "./format";

export const SEVERITY_LEDS: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };

export const worstLed = (list: readonly EpisodeView[]): LedState | null => {
  const found = (["error", "warning", "info"] as const).find((s) => list.some((e) => e.severity === s));
  return found === undefined ? null : SEVERITY_LEDS[found];
};

export function timingLed(view: TimingView): LedState {
  const worst = worstLed(view.episodes);
  if (worst === "err" || worst === "warn") return worst;
  const { timing, buffers, rules } = view;
  if (timing.type === "waiting" || timing.type === "running") return "run";
  if (timing.type !== "done" || (!rules.timing && !rules.buffer)) return "off";
  if (buffers.type === "waiting" || buffers.type === "running") return "run";
  const all = rules.timing && rules.buffer && rules.threshold_ms > 0 && buffers.type === "done" && view.buffers_rules == null && gapsOf(view.unjudged).length === 0;
  return all && view.verdict === "ok" && view.episodes_total === 0 && !view.stale ? "ok" : "info";
}

/** Pourquoi rien de la dérive n'est mesurable ; `null` : une courbe au moins existe. */
function noDrift(view: TimingView): TimingReason | null {
  const own = (["cadence", "margin", "av"] as const).flatMap((id) => view.curves.find((c) => c.id === id) ?? []);
  return own.some((c) => c.available) ? null : (own.find((c) => c.reason !== null)?.reason ?? null);
}

/** La même conclusion, en texte, qui ne nomme que ce qui a été jugé ; `notes` : ce qui n'est pas jugé sans rien changer au verdict. */
export function summary(view: TimingView, l: UiLocale, t: Translate): { led: LedState; text: string; notes: string[] } {
  const led = timingLed(view);
  if (view.timing.type !== "done") return { led, text: t("timing-pending"), notes: [] };
  const notes = notesOf(view.unjudged, l, t);
  const gaps = gapsText(view.unjudged, t);
  const { rules } = view;
  /** Ce que les réglages coupent, qu'il y ait des défauts ou non. */
  const off = [
    ...(rules.timing ? [] : [t("timing-rules-timing-off")]),
    ...(rules.buffer ? [] : [t("timing-rules-buffer-off")]),
    ...(rules.threshold_ms === 0 ? [t("timing-threshold-off")] : []),
  ];
  if (view.episodes.length > 0) return { led, text: off.length === 0 ? (gaps ?? "") : [...(gaps === null ? [] : [`${gaps}.`]), ...off].join(" "), notes };
  if (!rules.timing && !rules.buffer) return { led, text: t("timing-rules-off"), notes: [] };
  const { buffers } = view;
  const passOver = buffers.type === "done" && view.buffers_rules == null && !view.stale;
  const simulated = modelsOf(view).filter((m) => m.bands.length > 0);
  const missing = noDrift(view);
  const rest = [
    ...(missing === null || !rules.timing ? [] : [t("timing-unmeasured", { why: whyText(missing, t) })]),
    // Une estimation n'est jamais un verdict.
    ...(passOver && rules.buffer && simulated.some((m) => m.estimated) ? [t("timing-estimate-unjudged")] : []),
    ...off,
    // Des règles changées ne se disent que d'un contrôle fini : sinon, il n'a rendu aucun défaut.
    ...(view.buffers.type !== "done" ? [`${t("timing-buffers-unchecked")}.`] : view.buffers_rules != null ? [t("timing-buffers-rules")] : []),
  ];
  const found = ((): string => {
    if (gaps !== null) return t("timing-none-but", { gaps });
    // Sans la passe des buffers, le moteur ne conclut pas : cela ne veut pas dire que rien n'a été jugé, sauf
    // si les règles de timing sont coupées.
    const buffersMissing = rules.timing && (view.buffers.type !== "done" || view.buffers_rules != null || view.stale);
    if (view.verdict !== "ok" && !buffersMissing) return t("timing-none-judged");
    const timing = rules.timing && missing === null;
    // Sans courbe déclarée, aucun buffer n'a de règle à juger.
    const judged = passOver && rules.buffer && simulated.some((m) => !m.estimated);
    if (judged) return t(timing ? "timing-none-all" : "timing-none-buffers");
    return timing ? t("timing-none") : "";
  })();
  return { led, text: [found, ...rest].filter((x) => x !== "").join(" "), notes };
}
