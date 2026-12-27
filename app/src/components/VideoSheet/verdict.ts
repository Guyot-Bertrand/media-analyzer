// Les six verdicts d'une ligne de la fiche, dans l'ordre de la légende, et leurs noms.
import type { Verdict } from "@contract";

export const VERDICT_LABELS = {
  ok: "sheet-verdict-ok",
  warning: "sheet-verdict-warning",
  error: "sheet-verdict-error",
  pending: "sheet-verdict-pending",
  not_applicable: "sheet-verdict-na",
  not_declared: "sheet-verdict-undeclared",
} as const satisfies Record<Verdict, string>;

export const VERDICTS = Object.keys(VERDICT_LABELS) as Verdict[];
