// LED des onglets Syntaxe et Transport (Main.dc.html) : ce que rend le moteur, jamais déduit.
// État de la dernière analyse du genre (`analyses`, `AnalysisRef::state`) et compteurs du rapport
// de la famille de l'onglet (`report_counts`). Jamais lancée : inactive, quels que soient les
// messages de l'indexation (spec M7 §2 n°4 : pas encore analysé = inactive). Sinon, dans cet ordre :
// erreurs, avertissements, analyse en cours, annulée ou en échec (inactive : une analyse qui n'a pas
// fini ne dit rien de conforme), enfin finie sans faute. Syntaxe : « conforme » seulement si la conformité de
// toutes les vidéos a été jugée en entier, sinon « information » (syntaxe seule, règles non jugées, paramètres
// illisibles). Transport : « information », jamais « conforme » (des indicateurs TR 101 290 peuvent rester non
// évaluables). Timing : `timingLed`, la même que son panneau Défauts.
import type { RunState } from "@contract";
import type { LedState } from "../Led/Led";

/** Onglets qui portent une LED. */
export type LedTab = "syntax" | "transport" | "timing";

export function tabLed(
  tab: Exclude<LedTab, "timing">,
  run: RunState | null,
  counts: { errors: number; warnings: number } | null,
  judged = false,
): LedState {
  if (run === null) return "off";
  if (counts !== null && counts.errors > 0) return "err";
  if (counts !== null && counts.warnings > 0) return "warn";
  if (run === "running") return "run";
  // Compteurs pas encore lus : aucune absence de faute n'est affirmée.
  if (run !== "complete" || counts === null) return "off";
  return tab === "syntax" && judged ? "ok" : "info";
}
